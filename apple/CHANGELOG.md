# Changelog

All notable changes to TablePro will be documented in this file.

The format is based on [Keep a Changelog 1.1.0](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

Unreleased changes are files in `changelog.d/`.

<!-- towncrier release notes start -->

## [0.93.2](https://github.com/TableProApp/TablePro/releases/tag/v0.93.2) - 2027-01-02 [CRITICAL]

### Fixed

- Since 0.21.0, Cloudflare D1 showed whole numbers above 9007199254740992 rounded, and an edit could reach another row. ([#5934](https://github.com/TableProApp/TablePro/pull/5934))
- Comments in SQL on StarRocks and Doris connections were read by MySQL's rules. ([#5938](https://github.com/TableProApp/TablePro/pull/5938))


## [0.93.1](https://github.com/TableProApp/TablePro/releases/tag/v0.93.1) - 2026-12-30

### Fixed

- TablePro quit when you pressed Stop on PostgreSQL, or ran a Redis or Teradata command, as the connection dropped. ([#5791](https://github.com/TableProApp/TablePro/pull/5791))
- Folding a long block in the JSON or SQL editor could leave the lines after it blank until you scrolled. ([#5793](https://github.com/TableProApp/TablePro/pull/5793))


## [0.93.0](https://github.com/TableProApp/TablePro/releases/tag/v0.93.0) - 2026-12-27 [CRITICAL]

**Terminal tabs.** Turn on Terminal in Settings > Plugins to open a shell, or a client such as psql, next to your tables. <!-- symbol: terminal -->
**SSH shell.** With Terminal on, open a shell on the server your connection tunnels through, even while the database is down. <!-- symbol: network -->
**Review Changes.** See each added, edited and deleted row with its old and new values before you save. <!-- symbol: checklist -->
**Copy To.** One sheet copies objects or rows to another connection, and opens that connection for you. <!-- symbol: doc.on.doc -->
**Menus.** The menu bar has the commands that were only in context menus, under the same names. <!-- symbol: filemenu.and.selection -->
**Safer restores.** A restored PostgreSQL or MySQL dump leaves the tables, triggers and routines outside its target alone. <!-- symbol: externaldrive.badge.checkmark -->

### Added

- A Terminal module adds shell tabs and opens a connection in psql, mysql, mariadb, sqlite3 or redis-cli. ([#5012](https://github.com/TableProApp/TablePro/pull/5012))
- Shortcut presets now set the New Terminal Tab key when the app they come from has one. ([#5020](https://github.com/TableProApp/TablePro/pull/5020))
- The connection rail's Control-click menu opens a connection in its command-line client, on the database the row names. ([#5032](https://github.com/TableProApp/TablePro/pull/5032))
- A connection through an SSH tunnel, SOCKS proxy, Cloud SQL Proxy, Cloudflare or tunnel command opens in its own client. ([#5042](https://github.com/TableProApp/TablePro/pull/5042))
- Open in client now opens MongoDB, ClickHouse, SQL Server and Oracle connections in their own command-line clients. ([#5049](https://github.com/TableProApp/TablePro/pull/5049))
- Jump between a terminal's prompts and select the last command's output, when the shell marks its prompts. ([#5052](https://github.com/TableProApp/TablePro/pull/5052))
- A program in a terminal can copy text to the clipboard while its tab has the keyboard, and can never read it. ([#5052](https://github.com/TableProApp/TablePro/pull/5052))
- A terminal program's notification shows while its window is not in front, and clicking it opens the tab. ([#5052](https://github.com/TableProApp/TablePro/pull/5052))
- A new terminal tab opened from a terminal tab starts in its folder, when the shell reports one. ([#5052](https://github.com/TableProApp/TablePro/pull/5052))
- The welcome window goes full screen, fits half the screen, and shrinks to 640 by 400 points. ([#5059](https://github.com/TableProApp/TablePro/pull/5059))
- Run File runs a query tab's whole text through the connection's own command-line client in a terminal tab. ([#5071](https://github.com/TableProApp/TablePro/pull/5071))
- Open SSH Shell in the Database menu opens a shell on the server a connection's SSH tunnel runs through. ([#5072](https://github.com/TableProApp/TablePro/pull/5072))
- Dameng connections can use TLS, from Preferred to Verify Identity, with a client certificate. ([#5113](https://github.com/TableProApp/TablePro/pull/5113))
- Users & Roles manages Dameng users, roles and privileges. ([#5113](https://github.com/TableProApp/TablePro/pull/5113))
- Dameng tables show and edit their triggers and check constraints. ([#5113](https://github.com/TableProApp/TablePro/pull/5113))
- Close Connection (⌃⌘W) and Disconnect (⌥⌘.) now have default keyboard shortcuts and can be rebound in Settings by @joelhy. ([#5270](https://github.com/TableProApp/TablePro/pull/5270))
- Choose in Settings > General whether a click on a table in the sidebar opens it or only selects it. ([#5324](https://github.com/TableProApp/TablePro/pull/5324))
- Open SSH Shell works while the database is down, from the window that says why it didn't connect. ([#5508](https://github.com/TableProApp/TablePro/pull/5508))
- Customize Toolbar offers an Assistant button. ([#5517](https://github.com/TableProApp/TablePro/pull/5517))
- Data > Column has the column header's commands, such as Fill Column, Filter by Value and Freeze Up to This Column. ([#5517](https://github.com/TableProApp/TablePro/pull/5517))
- Navigate > Go to Referenced Row opens the row that the selected foreign key points to. ([#5517](https://github.com/TableProApp/TablePro/pull/5517))
- Debug Again starts a failed routine again with the arguments it had. ([#5518](https://github.com/TableProApp/TablePro/pull/5518))
- Maintenance runs in the background or stops, and its result shows above the connection's content. ([#5518](https://github.com/TableProApp/TablePro/pull/5518))
- Query Insights rows can be selected. Return opens the query and Cmd-C copies it. ([#5518](https://github.com/TableProApp/TablePro/pull/5518))
- Review Changes lists each added, edited and deleted row with its old and new values and its own SQL. ([#5529](https://github.com/TableProApp/TablePro/pull/5529))
- On iPhone and iPad, Open Settings appears when iOS may be blocking your local network. ([#5532](https://github.com/TableProApp/TablePro/pull/5532))
- On iPhone and iPad, a saved query's text can be read without adding it to the editor. ([#5534](https://github.com/TableProApp/TablePro/pull/5534))
- On iPhone and iPad, touching and holding a table in Objects offers New Query from Table. ([#5534](https://github.com/TableProApp/TablePro/pull/5534))
- The array editor, attached pictures, suggested changes and plan steps have buttons for their right-click commands. ([#5542](https://github.com/TableProApp/TablePro/pull/5542))
- Cmd-C in MCP Activity copies the selected entry's details, and a button copies its connection's ID. ([#5542](https://github.com/TableProApp/TablePro/pull/5542))
- View > Expand All and Collapse All open and close a query plan's tree, or a JSON or PHP value's. ([#5542](https://github.com/TableProApp/TablePro/pull/5542))
- Edit > Copy Special copies names, definitions, JSON and CSV from the lists in Structure. ([#5542](https://github.com/TableProApp/TablePro/pull/5542))
- The Delete key removes an image you attached to the assistant. ([#5543](https://github.com/TableProApp/TablePro/pull/5543))
- Right-click a filter or a highlight rule to move it up or down. ([#5543](https://github.com/TableProApp/TablePro/pull/5543))
- On iPhone and iPad, Korean, Vietnamese and Chinese for the texts that still showed in English. ([#5546](https://github.com/TableProApp/TablePro/pull/5546))
- French, Korean, Turkish, Vietnamese and Chinese for the texts that still showed in English, over half in most. ([#5546](https://github.com/TableProApp/TablePro/pull/5546))

### Changed

- Stopping a Dameng query as a DBA account keeps the connection and its open transaction. ([#5113](https://github.com/TableProApp/TablePro/pull/5113))
- Users & Roles applies staged changes to the list as the server holds it now instead of asking for a refresh. ([#5251](https://github.com/TableProApp/TablePro/pull/5251))
- Connection search finds abbreviations, such as pdb for Production DB, when nothing contains the text by @joelhy. ([#5375](https://github.com/TableProApp/TablePro/pull/5375))
- Return in the Welcome search picks the matching connection, not its group or a row selected before by @joelhy. ([#5375](https://github.com/TableProApp/TablePro/pull/5375))
- On iPhone and iPad, the database and schema show under the title of every table and query. ([#5464](https://github.com/TableProApp/TablePro/pull/5464))
- Clear Results is now Close All Results, under Query > Results and in the result menu. ([#5471](https://github.com/TableProApp/TablePro/pull/5471))
- Close Result Tab is now Close Result, and Cancel Query in the Server Dashboard is now Stop Query. ([#5471](https://github.com/TableProApp/TablePro/pull/5471))
- Preview SQL is now Review Changes, in the Data menu, and is no longer a toolbar button. ([#5481](https://github.com/TableProApp/TablePro/pull/5481))
- With several users selected, the right-click menu offers only Copy Names and Drop. ([#5485](https://github.com/TableProApp/TablePro/pull/5485))
- On iPhone and iPad, tapping the Safe Mode badge tells you what the level does. ([#5489](https://github.com/TableProApp/TablePro/pull/5489))
- On iPhone and iPad, Edit stays at the top of the connection list with projects, and Settings moves into More. ([#5489](https://github.com/TableProApp/TablePro/pull/5489))
- On iPhone and iPad, the Projects sheet has an Edit button to reorder them. ([#5489](https://github.com/TableProApp/TablePro/pull/5489))
- Start Empty asks first when this Mac has changes that were never uploaded. ([#5498](https://github.com/TableProApp/TablePro/pull/5498))
- On iPhone and iPad, each filter condition has a Remove Condition button. ([#5504](https://github.com/TableProApp/TablePro/pull/5504))
- On iPhone and iPad, the menu of a result card names the column it copies. ([#5504](https://github.com/TableProApp/TablePro/pull/5504))
- Context menus leave out commands that can't run instead of dimming them. ([#5517](https://github.com/TableProApp/TablePro/pull/5517))
- Preview FK Reference is now Preview Referenced Row, in the Navigate menu. ([#5517](https://github.com/TableProApp/TablePro/pull/5517))
- Toggle Fold, Fold All and Unfold All are in Query > Code Folding. ([#5517](https://github.com/TableProApp/TablePro/pull/5517))
- Back Up and Restore show the folder and file as a path you can drop onto, and Export's format menu has a label. ([#5519](https://github.com/TableProApp/TablePro/pull/5519))
- Copy To is one sheet for objects and rows, with search and Select All, and it opens the target connection for you. ([#5519](https://github.com/TableProApp/TablePro/pull/5519))
- Rename Tag opens a small sheet, which says so when another tag already has the name. ([#5520](https://github.com/TableProApp/TablePro/pull/5520))
- SSH and credential menus both say Enter Below when a connection does not use a saved profile. ([#5520](https://github.com/TableProApp/TablePro/pull/5520))
- Making or editing a profile from a connection opens a page with Back in the same sheet, not a second sheet. ([#5520](https://github.com/TableProApp/TablePro/pull/5520))
- Jump hosts are one list you drag to reorder, the same in the connection editor and in SSH profiles. ([#5520](https://github.com/TableProApp/TablePro/pull/5520))
- The filter bar's menu says in words why a saved filter doesn't fit the open table. ([#5521](https://github.com/TableProApp/TablePro/pull/5521))
- ClickHouse's Parts tab names the partition when it asks to drop or detach it, and shows Active as a checkbox. ([#5522](https://github.com/TableProApp/TablePro/pull/5522))
- Query plan steps read like the rest of the inspector, with times such as 0.123 ms. ([#5523](https://github.com/TableProApp/TablePro/pull/5523))
- Compare Results has its controls in the toolbar and the counts under its title, and can switch to another result. ([#5523](https://github.com/TableProApp/TablePro/pull/5523))
- New Type and the sheets that change a type suggest the types your database has, your own included. ([#5524](https://github.com/TableProApp/TablePro/pull/5524))
- A set column opens a checkbox list in the grid and the inspector, so you pick several values at once. ([#5524](https://github.com/TableProApp/TablePro/pull/5524))
- The Protobuf, Avro and MessagePack window has Tree, Text and Hex in its toolbar, dimmed until the value is read. ([#5524](https://github.com/TableProApp/TablePro/pull/5524))
- Errors in Compare & Sync offer the next step, such as Try Again or Compare. ([#5525](https://github.com/TableProApp/TablePro/pull/5525))
- Deleting a saved comparison can be undone with Command-Z. ([#5525](https://github.com/TableProApp/TablePro/pull/5525))
- A data file that won't open offers Try Again and Show in Finder. ([#5525](https://github.com/TableProApp/TablePro/pull/5525))
- The setup guide explains the Keychain prompts next to Include Passwords, without an extra window. ([#5526](https://github.com/TableProApp/TablePro/pull/5526))
- One sheet lists everything a connection wants to use on your Mac, with one answer for all of it. ([#5526](https://github.com/TableProApp/TablePro/pull/5526))
- The connection switcher and Choose Tables are only as tall as their rows. ([#5527](https://github.com/TableProApp/TablePro/pull/5527))
- The Welcome window with no connections shows New Connection and Open Sample Database once, not three times. ([#5527](https://github.com/TableProApp/TablePro/pull/5527))
- What's New shows each highlight of a release as a row with a symbol, a title and one sentence. ([#5527](https://github.com/TableProApp/TablePro/pull/5527))
- Always Allow in the Assistant says which requests it covers and on which connection. ([#5528](https://github.com/TableProApp/TablePro/pull/5528))
- Connected Clients and Connect a Client can turn on the MCP server, or try again when it couldn't start. ([#5528](https://github.com/TableProApp/TablePro/pull/5528))
- Alerts in Welcome, Settings and Account share one style, and red is kept for losses you didn't ask for. ([#5530](https://github.com/TableProApp/TablePro/pull/5530))
- Questions before a delete, removal or reset name the item and say what is lost, and Return confirms them. ([#5530](https://github.com/TableProApp/TablePro/pull/5530))
- On iPhone and iPad, connection fields keep their names, Host starts empty, and Test Connection stays at the bottom. ([#5533](https://github.com/TableProApp/TablePro/pull/5533))
- On iPhone and iPad, rows, pages and query results all have the same Copy as and Share as menus. ([#5535](https://github.com/TableProApp/TablePro/pull/5535))
- On iPhone and iPad, a finished export shows what it wrote, with a Share button for the file. ([#5535](https://github.com/TableProApp/TablePro/pull/5535))
- On iPhone and iPad, the Quick Connect widget shows your favorite connections first. ([#5536](https://github.com/TableProApp/TablePro/pull/5536))
- On iPhone and iPad, a wide window shows a table as a grid and a narrow one as cards, unless you choose. ([#5537](https://github.com/TableProApp/TablePro/pull/5537))
- On iPad, a row opens beside its table or query results, where a table's row can be edited. ([#5537](https://github.com/TableProApp/TablePro/pull/5537))
- On iPhone and iPad, the Truncate and Drop questions name the table in their title. ([#5538](https://github.com/TableProApp/TablePro/pull/5538))
- Every button that opens SQL in a tab says Open in New Tab, and the one to the Welcome window Manage Connections. ([#5540](https://github.com/TableProApp/TablePro/pull/5540))
- Notes and failures in Structure, plans, table lists and binary values look like the app's other notices. ([#5541](https://github.com/TableProApp/TablePro/pull/5541))
- The right-click menu in Structure calls Copy As by its menu bar name, Copy Special. ([#5542](https://github.com/TableProApp/TablePro/pull/5542))
- On iPhone and iPad, Execute is now Run, Truncate Table is Delete All Rows, and filters use the Mac's words. ([#5545](https://github.com/TableProApp/TablePro/pull/5545))
- On iPhone and iPad, CSV and Excel exports use the same names for the same options. ([#5545](https://github.com/TableProApp/TablePro/pull/5545))

### Removed

- Always Allow on an outside MCP server's request, which never did more than Run. Those requests always ask. ([#5549](https://github.com/TableProApp/TablePro/pull/5549))

### Fixed

- Restore Dump on PostgreSQL failed when the dump named a tablespace the server does not have. ([#5026](https://github.com/TableProApp/TablePro/pull/5026))
- Restore Dump on PostgreSQL failed when the database already had one of the dump's publications, such as Debezium's. ([#5026](https://github.com/TableProApp/TablePro/pull/5026))
- Restore Dump on PostgreSQL failed on a dump from a newer pg_dump when the pg_restore on PATH was older. ([#5026](https://github.com/TableProApp/TablePro/pull/5026))
- On PostgreSQL, the Server Dashboard hid other users' sessions from an account without monitoring rights by @err0rgod. ([#5046](https://github.com/TableProApp/TablePro/pull/5046))
- Terminating or cancelling a PostgreSQL session that had already ended showed no message by @err0rgod. ([#5046](https://github.com/TableProApp/TablePro/pull/5046))
- Selecting a result while its rows were spilling to disk waited for the spill to finish by @err0rgod. ([#5048](https://github.com/TableProApp/TablePro/pull/5048))
- Switching tabs could pause while another result's rows were spilling to disk by @err0rgod. ([#5048](https://github.com/TableProApp/TablePro/pull/5048))
- A notification that came up while macOS was asking for notification permission was lost. ([#5052](https://github.com/TableProApp/TablePro/pull/5052))
- A table that grew since it was counted kept its old row total, with the new rows out of reach by @err0rgod. ([#5054](https://github.com/TableProApp/TablePro/pull/5054))
- Refreshing a large table removed its row total by @err0rgod. ([#5054](https://github.com/TableProApp/TablePro/pull/5054))
- Clearing a filter could leave the filtered row total on the whole table, with the next page out of reach by @err0rgod. ([#5054](https://github.com/TableProApp/TablePro/pull/5054))
- DDL, object source, diffs and code fields drew System Mono instead of the Editor font. ([#5058](https://github.com/TableProApp/TablePro/pull/5058))
- Open in client logged in to ClickHouse as the username with its surrounding spaces removed. ([#5061](https://github.com/TableProApp/TablePro/pull/5061))
- Open in client refused a MongoDB host field with a port, several hosts or an IPv6 address in brackets. ([#5061](https://github.com/TableProApp/TablePro/pull/5061))
- Open in client kept certificate files for a MongoDB seed list with TLS off, which the connection does not use. ([#5061](https://github.com/TableProApp/TablePro/pull/5061))
- Sorting a result by its header broke a query ending in LIMIT, FOR UPDATE, a SQL Server OPTION or a comment. ([#5083](https://github.com/TableProApp/TablePro/pull/5083))
- On iOS, an Oracle table with no primary key and a LOB first column failed to load its rows. ([#5083](https://github.com/TableProApp/TablePro/pull/5083))
- MCP browse_table returned every column on Oracle and SQL Server, not only the ones it was asked for. ([#5083](https://github.com/TableProApp/TablePro/pull/5083))
- Renaming an Oracle view failed with ORA-00922. ([#5083](https://github.com/TableProApp/TablePro/pull/5083))
- Browsing, exporting or limiting rows on Oracle 11g failed with ORA-00933. ([#5083](https://github.com/TableProApp/TablePro/pull/5083))
- Dameng: NCHAR, CHARACTER VARYING, NUMBER, REAL, IMAGE and other declared aliases showed raw bytes. ([#5090](https://github.com/TableProApp/TablePro/pull/5090))
- Dameng: Chinese text in queries and cell edits turned into garbled text on GB18030 databases. ([#5090](https://github.com/TableProApp/TablePro/pull/5090))
- Dameng: INTERVAL values showed packed bytes, and zoned TIME and DATETIME values lost their offset. ([#5090](https://github.com/TableProApp/TablePro/pull/5090))
- Dameng: Korean text on EUC-KR databases was garbled. ([#5090](https://github.com/TableProApp/TablePro/pull/5090))
- Dameng: TEXT and CLOB values of 130 to 200 bytes showed as NULL. ([#5090](https://github.com/TableProApp/TablePro/pull/5090))
- Dameng: FLOAT columns showed 0. ([#5090](https://github.com/TableProApp/TablePro/pull/5090))
- Editing or exporting a disabled Dameng trigger enabled it again. ([#5113](https://github.com/TableProApp/TablePro/pull/5113))
- A Dameng SQL export with identity values failed to import. ([#5113](https://github.com/TableProApp/TablePro/pull/5113))
- A Dameng read that called a function with side effects ran twice after a dropped connection. ([#5113](https://github.com/TableProApp/TablePro/pull/5113))
- The Dameng query result limit read the whole result before cutting it. ([#5113](https://github.com/TableProApp/TablePro/pull/5113))
- Reading a large Dameng CLOB or BLOB showed an empty cell. ([#5113](https://github.com/TableProApp/TablePro/pull/5113))
- Dameng TIMESTAMP WITH LOCAL TIME ZONE values showed in the server's time zone instead of yours. ([#5113](https://github.com/TableProApp/TablePro/pull/5113))
- Stopping a Dameng query could report a write queued behind it as stopped after it had run. ([#5113](https://github.com/TableProApp/TablePro/pull/5113))
- Saving a large text or binary value to Dameng stored it empty. ([#5113](https://github.com/TableProApp/TablePro/pull/5113))
- Schema compare dropped UNIQUE constraints on Dameng tables. ([#5113](https://github.com/TableProApp/TablePro/pull/5113))
- Dameng index DDL lost descending columns and function-based indexes. ([#5113](https://github.com/TableProApp/TablePro/pull/5113))
- Editing a check constraint that is not enforced, such as a PostgreSQL NOT VALID one, added it back enforced. ([#5113](https://github.com/TableProApp/TablePro/pull/5113))
- Binary values in a Dameng SQL export or data sync were written as numbers. ([#5113](https://github.com/TableProApp/TablePro/pull/5113))
- Revoking a Dameng table privilege also removed the account's column grants. ([#5113](https://github.com/TableProApp/TablePro/pull/5113))
- Dameng queries saw rows other sessions had not committed. ([#5113](https://github.com/TableProApp/TablePro/pull/5113))
- Stopping a data sync could commit it, or leave its transaction and IDENTITY_INSERT open on the connection. ([#5113](https://github.com/TableProApp/TablePro/pull/5113))
- A health check that failed while MySQL or MariaDB reconnected no longer drops the connection a query had just restored. ([#5147](https://github.com/TableProApp/TablePro/pull/5147))
- A metadata request could get a connection the request before it had closed. ([#5159](https://github.com/TableProApp/TablePro/pull/5159))
- A Kafka message committed after an aborted transaction of the same producer could be missing. ([#5159](https://github.com/TableProApp/TablePro/pull/5159))
- On macOS, MySQL and MariaDB reads reconnect after the server closes an idle session, over TLS too, instead of failing. ([#5159](https://github.com/TableProApp/TablePro/pull/5159))
- Restoring a PostgreSQL dump could drop columns of other tables that used the same enum type. ([#5159](https://github.com/TableProApp/TablePro/pull/5159))
- Oracle kept the old schema after a statement changed it. ([#5159](https://github.com/TableProApp/TablePro/pull/5159))
- On iOS, a DuckDB connection moved to another file could still open and write to the old one. ([#5159](https://github.com/TableProApp/TablePro/pull/5159))
- An SQL export dropped an object whose definition it could not read, and wrote nothing to create it again. ([#5159](https://github.com/TableProApp/TablePro/pull/5159))
- The Users & Roles review, Copy All, confirmations and server errors showed new passwords in plain text. ([#5159](https://github.com/TableProApp/TablePro/pull/5159))
- Snowflake could not read routines whose names held lowercase letters, dots or quotes. ([#5159](https://github.com/TableProApp/TablePro/pull/5159))
- Dameng kept the old schema or backslash setting after a block, procedure or statement changed it. ([#5159](https://github.com/TableProApp/TablePro/pull/5159))
- On iOS, a connection whose Connection Type TablePro cannot read no longer opens a local file. ([#5159](https://github.com/TableProApp/TablePro/pull/5159))
- An SQL export of several schemas left out a sequence or type that shared its name with another schema's. ([#5159](https://github.com/TableProApp/TablePro/pull/5159))
- Users & Roles applied changes even after the accounts or their privileges had changed on the server. ([#5159](https://github.com/TableProApp/TablePro/pull/5159))
- Restoring a Snowflake, Trino or BigQuery dump could create tables in the source database. ([#5159](https://github.com/TableProApp/TablePro/pull/5159))
- SQL scripts from external clients on SQL Server could exceed their result size limit across batches. ([#5159](https://github.com/TableProApp/TablePro/pull/5159))
- Kafka pages could repeat or skip messages when timestamps in a partition were out of offset order. ([#5159](https://github.com/TableProApp/TablePro/pull/5159))
- After a lost MySQL connection, a user variable or session status read came back from the new session. ([#5159](https://github.com/TableProApp/TablePro/pull/5159))
- A first restore on SQL Server or MySQL failed on a trigger that did not exist yet. ([#5159](https://github.com/TableProApp/TablePro/pull/5159))
- Restoring an SQL dump could drop or fill a table of the same name in another schema. ([#5159](https://github.com/TableProApp/TablePro/pull/5159))
- Copying or transferring rows into a Dameng or SQL Server IDENTITY column failed. ([#5159](https://github.com/TableProApp/TablePro/pull/5159))
- An export listed a server-wide routine once for each database. ([#5159](https://github.com/TableProApp/TablePro/pull/5159))
- A table transfer could delete the target's rows before finding it could not read the target's columns. ([#5159](https://github.com/TableProApp/TablePro/pull/5159))
- On iOS, a MySQL query that timed out over TLS could keep running on the server. ([#5159](https://github.com/TableProApp/TablePro/pull/5159))
- Running a query on a Kafka topic could make a table tab's next page repeat or skip messages. ([#5159](https://github.com/TableProApp/TablePro/pull/5159))
- Dameng and SQL Server now refuse a change they cannot make to an existing IDENTITY column instead of skipping it. ([#5159](https://github.com/TableProApp/TablePro/pull/5159))
- MySQL refused later writes after a read-only transaction failed to end. ([#5159](https://github.com/TableProApp/TablePro/pull/5159))
- A Kafka page cut short by the read limit now says so, and exporting it fails instead of saving part of it. ([#5159](https://github.com/TableProApp/TablePro/pull/5159))
- Structure Compare missed a change to the seed or increment of an IDENTITY column. ([#5159](https://github.com/TableProApp/TablePro/pull/5159))
- A Dameng SQL export did not say how the file's backslashes are read. ([#5159](https://github.com/TableProApp/TablePro/pull/5159))
- Exports mixed up names that differ only in Unicode spelling, and names with dots in saved profiles. ([#5159](https://github.com/TableProApp/TablePro/pull/5159))
- Data Compare could match the wrong column when two names differed only in case. ([#5159](https://github.com/TableProApp/TablePro/pull/5159))
- A copied or synced IDENTITY column on Dameng or SQL Server started again at 1 with an increment of 1. ([#5159](https://github.com/TableProApp/TablePro/pull/5159))
- Copying or importing values into a PostgreSQL GENERATED ALWAYS identity column failed. ([#5159](https://github.com/TableProApp/TablePro/pull/5159))
- A failed save, copy or sync could leave IDENTITY_INSERT on for the queries after it. ([#5159](https://github.com/TableProApp/TablePro/pull/5159))
- A DuckDB file chosen on a Mac now reaches Windows through TablePro Sync, and the other way. ([#5159](https://github.com/TableProApp/TablePro/pull/5159))
- A Dameng query stopped without DBA rights left the next queries failing until the health check reconnected. ([#5159](https://github.com/TableProApp/TablePro/pull/5159))
- An SQL export of several databases created tables and indexes in the wrong database. ([#5159](https://github.com/TableProApp/TablePro/pull/5159))
- A BigQuery SQL dump wrote a view as a bare query, so it was not created on restore. ([#5159](https://github.com/TableProApp/TablePro/pull/5159))
- Rolled-back compressed Kafka messages could stop a read before a later committed message. ([#5159](https://github.com/TableProApp/TablePro/pull/5159))
- Reads for AI and external clients fetched past their size limit on Oracle, SQL Server, Dameng and ten other engines. ([#5159](https://github.com/TableProApp/TablePro/pull/5159))
- After a lost MySQL connection, a SELECT that calls a function could run twice and write twice. ([#5159](https://github.com/TableProApp/TablePro/pull/5159))
- An older DuckDB or Beancount plugin now refuses a connection whose file setting it cannot honor. ([#5159](https://github.com/TableProApp/TablePro/pull/5159))
- A MySQL view in a dump still named the source database after restore. ([#5159](https://github.com/TableProApp/TablePro/pull/5159))
- Read-Only missed calls inside MySQL executable comments, and took subquery columns for calls on Oracle and Dameng. ([#5159](https://github.com/TableProApp/TablePro/pull/5159))
- After a lost connection, a Dameng function called without parentheses could run twice. ([#5159](https://github.com/TableProApp/TablePro/pull/5159))
- Paging back through a Kafka topic with a long run of aborted messages could stop before older messages. ([#5159](https://github.com/TableProApp/TablePro/pull/5159))
- Restoring a MySQL dump into a copy dropped triggers and routines in the source database. ([#5159](https://github.com/TableProApp/TablePro/pull/5159))
- Changing DuckDB file access could undo a file change made on another device. ([#5159](https://github.com/TableProApp/TablePro/pull/5159))
- Refreshing Users & Roles could leave a pending privilege removal out of the review. ([#5159](https://github.com/TableProApp/TablePro/pull/5159))
- An SQL export of several schemas created views, routines and triggers in the wrong schema. ([#5159](https://github.com/TableProApp/TablePro/pull/5159))
- Restoring PostgreSQL functions failed when their tables were outside the current schema. ([#5159](https://github.com/TableProApp/TablePro/pull/5159))
- SQL Server char and varchar columns in Japanese and other non-Latin collations showed garbled text. ([#5193](https://github.com/TableProApp/TablePro/pull/5193))
- Changing the primary key of a SQL Server table with a non-Latin name failed with a syntax error. ([#5193](https://github.com/TableProApp/TablePro/pull/5193))
- The first sync after a DuckDB connection moved off iCloud could open its old file again. ([#5205](https://github.com/TableProApp/TablePro/pull/5205))
- iOS opened the local file of a DuckDB Remote or MotherDuck connection made on the Mac. ([#5209](https://github.com/TableProApp/TablePro/pull/5209))
- Two Unicode spellings of one file path or object name were treated as the same one. ([#5209](https://github.com/TableProApp/TablePro/pull/5209))
- A DuckDB file picked again at the same path on iOS kept the session open on the file it replaced. ([#5209](https://github.com/TableProApp/TablePro/pull/5209))
- Turning on DuckDB file access from a query error could show it on when the connection was not saved. ([#5209](https://github.com/TableProApp/TablePro/pull/5209))
- A DuckDB file access change for a file another device had moved the connection from was dropped without a word. ([#5209](https://github.com/TableProApp/TablePro/pull/5209))
- Object Copy made identity columns from PostgreSQL, Oracle and SAP HANA plain columns, or left them on copied keys. ([#5222](https://github.com/TableProApp/TablePro/pull/5222))
- A MySQL or MariaDB view restored into another database could still read the source database. ([#5222](https://github.com/TableProApp/TablePro/pull/5222))
- A PostgreSQL SQL dump could restore a sequence behind its keys, move it back, or drop one another table still read. ([#5222](https://github.com/TableProApp/TablePro/pull/5222))
- Exports of SQL Server text the server sent unreadable gave no warning that U+FFFD stood in for it. ([#5223](https://github.com/TableProApp/TablePro/pull/5223))
- Editing a row in a SQL Server table without a primary key could change another row that showed the same values. ([#5223](https://github.com/TableProApp/TablePro/pull/5223))
- SQL Server sql_variant cells showed NULL, and editing one failed with an operand type clash. ([#5223](https://github.com/TableProApp/TablePro/pull/5223))
- The euro sign in a SQL Server varchar under a Chinese (code page 936) collation showed as a replacement character. ([#5223](https://github.com/TableProApp/TablePro/pull/5223))
- On DuckDB, a USE you typed left the sidebar, completion and unqualified reads on the old schema. ([#5238](https://github.com/TableProApp/TablePro/pull/5238))
- On Dameng and Oracle, a function, trigger or view that changed the schema left TablePro on the old one. ([#5238](https://github.com/TableProApp/TablePro/pull/5238))
- On Dameng, a reconnect dropped temporary table rows and session settings without saying so. ([#5238](https://github.com/TableProApp/TablePro/pull/5238))
- Importing into SQL Server or Dameng refused identity values, and SQL Server import ignored the chosen schema. ([#5245](https://github.com/TableProApp/TablePro/pull/5245))
- Copying or saving rows in Dameng turned off an IDENTITY_INSERT you had turned on. ([#5245](https://github.com/TableProApp/TablePro/pull/5245))
- A stopped save, import, transfer or data sync, or one whose connection dropped, could report the wrong result. ([#5245](https://github.com/TableProApp/TablePro/pull/5245))
- Object Copy went on without a word when it could not restore the session's creation settings. ([#5245](https://github.com/TableProApp/TablePro/pull/5245))
- Two Kafka tabs on the same topic moved each other's pages, so one repeated or skipped messages. ([#5248](https://github.com/TableProApp/TablePro/pull/5248))
- Kafka paging back past long runs of aborted transactions stopped making progress on brokers before 2.8. ([#5248](https://github.com/TableProApp/TablePro/pull/5248))
- MCP clients and the AI assistant made many drivers load a whole large result before stopping at the size limit. ([#5248](https://github.com/TableProApp/TablePro/pull/5248))
- Users & Roles saved in another database or Oracle container after another tab moved the shared connection. ([#5251](https://github.com/TableProApp/TablePro/pull/5251))
- A PostgreSQL error in Users & Roles could show part of a new password. ([#5251](https://github.com/TableProApp/TablePro/pull/5251))
- Users & Roles kept a batch that stopped part way staged, so a password change that ran was sent again. ([#5251](https://github.com/TableProApp/TablePro/pull/5251))
- Users & Roles saved inside a transaction open on the connection, where a later rollback took the changes back. ([#5251](https://github.com/TableProApp/TablePro/pull/5251))
- Revoking a table privilege in Users & Roles on PostgreSQL also removed the role's column grants of it. ([#5251](https://github.com/TableProApp/TablePro/pull/5251))
- Users & Roles kept staged changes for a name another admin created, and replayed a whole alter after a refresh. ([#5251](https://github.com/TableProApp/TablePro/pull/5251))
- On iPhone and iPad, a SQLite connection retyped to DuckDB could not be made a Local File one. ([#5257](https://github.com/TableProApp/TablePro/pull/5257))
- Test Connection tested a file the connection no longer opens after another device moved it. ([#5257](https://github.com/TableProApp/TablePro/pull/5257))
- On iPhone and iPad, a connection edit that changes how it connects could end the session another window opened. ([#5257](https://github.com/TableProApp/TablePro/pull/5257))
- On iPhone and iPad, a DuckDB file picked again at the same path was dropped when another device had moved it. ([#5257](https://github.com/TableProApp/TablePro/pull/5257))
- On iPhone and iPad, a connection save that failed still stored its passwords, and Duplicate mixed two versions. ([#5257](https://github.com/TableProApp/TablePro/pull/5257))
- iCloud sync on iPhone and iPad could turn DuckDB file access back on after another device turned it off. ([#5257](https://github.com/TableProApp/TablePro/pull/5257))
- Saving a connection in the Mac editor right after a sync could undo the change the sync brought in. ([#5257](https://github.com/TableProApp/TablePro/pull/5257))
- Changing only the Unicode spelling of an SSH key, certificate or tunnel binary path did not save. ([#5258](https://github.com/TableProApp/TablePro/pull/5258))
- Copy To, the join builder and iOS row import merged tables whose names differed only in Unicode form. ([#5258](https://github.com/TableProApp/TablePro/pull/5258))
- Redis keys, hash fields and stream fields whose names differed only in Unicode form showed as one entry. ([#5258](https://github.com/TableProApp/TablePro/pull/5258))
- iOS listed two Redis keys whose names differed only in Unicode form as one row and one selection. ([#5258](https://github.com/TableProApp/TablePro/pull/5258))
- Export warnings about unreadable text merged two tables whose schema and name joined to the same dotted text. ([#5258](https://github.com/TableProApp/TablePro/pull/5258))
- Copy To could write into, replace or drop a target whose name matched the selected one but for case or Unicode form. ([#5258](https://github.com/TableProApp/TablePro/pull/5258))
- PostgreSQL: a revoke the server would keep as another role's grant is refused, naming the role to connect as. ([#5263](https://github.com/TableProApp/TablePro/pull/5263))
- Kafka: a table tab's browse statement run from History or a query tab no longer moves that tab's pages. ([#5263](https://github.com/TableProApp/TablePro/pull/5263))
- Table Transfer dropped the warnings of tables it had copied when a later table failed or was stopped. ([#5266](https://github.com/TableProApp/TablePro/pull/5266))
- SQL export warned of a foreign key cycle when a table pointed at another that reads its identity. ([#5266](https://github.com/TableProApp/TablePro/pull/5266))
- Import with Delete existing rows could empty the table and then fail to read its columns. ([#5266](https://github.com/TableProApp/TablePro/pull/5266))
- A PostgreSQL data-only SQL export moved sequences that the target column does not read. ([#5266](https://github.com/TableProApp/TablePro/pull/5266))
- Data sync counted a statement as not run when the connection dropped before the reply or Oracle stored it with errors. ([#5266](https://github.com/TableProApp/TablePro/pull/5266))
- Object Copy left identity keys behind their sequence after a Stop or a failed table. ([#5266](https://github.com/TableProApp/TablePro/pull/5266))
- Dropping a PostgreSQL identity was refused when the new default only named nextval in a string or a comment. ([#5266](https://github.com/TableProApp/TablePro/pull/5266))
- SQL export counted unreadable text in generated columns it never writes. ([#5266](https://github.com/TableProApp/TablePro/pull/5266))
- A shortcut set to keypad Enter ran on Return instead by @joelhy. ([#5270](https://github.com/TableProApp/TablePro/pull/5270))
- Closing a connection, disconnecting or quitting could lose a cell edit that was not yet saved by @joelhy. ([#5270](https://github.com/TableProApp/TablePro/pull/5270))
- The AI assistant suggested relating a table to its own sequence or a view. ([#5272](https://github.com/TableProApp/TablePro/pull/5272))
- SQL completion offered columns after a MySQL user variable such as @u.2. ([#5272](https://github.com/TableProApp/TablePro/pull/5272))
- SQL completion lost a table named with a reserved word after its schema, or read a clause after a table as its alias. ([#5272](https://github.com/TableProApp/TablePro/pull/5272))
- Dameng and Oracle missed code a DDL statement made or changed for up to a minute after it ran. ([#5277](https://github.com/TableProApp/TablePro/pull/5277))
- Dameng did not warn that rows a query's function wrote to a temporary table were lost with the session. ([#5277](https://github.com/TableProApp/TablePro/pull/5277))
- DuckDB cut a search path of several schemas to its first one when it reopened the database file. ([#5277](https://github.com/TableProApp/TablePro/pull/5277))
- Oracle reconnected a dropped session without a word, losing its settings, temporary table rows and schema. ([#5277](https://github.com/TableProApp/TablePro/pull/5277))
- Saving an edit to a SQL Server table with no primary key could change a row another client added in the meantime. ([#5283](https://github.com/TableProApp/TablePro/pull/5283))
- Long Traditional Chinese text in a SQL Server column could show a stray character after one that could not be read. ([#5283](https://github.com/TableProApp/TablePro/pull/5283))
- Revoking a PostgreSQL privilege across thousands of tables in Users & Roles no longer freezes the app. ([#5292](https://github.com/TableProApp/TablePro/pull/5292))
- Object Copy to Oracle no longer leaves an ALWAYS identity as BY DEFAULT when a later table fails to create. ([#5292](https://github.com/TableProApp/TablePro/pull/5292))
- On iPhone and iPad, a connection change during an unsaved row edit ended the session, so the edit could not be saved. ([#5299](https://github.com/TableProApp/TablePro/pull/5299))
- On iPhone and iPad, Duplicate did nothing on screen when the copy could not be saved. ([#5299](https://github.com/TableProApp/TablePro/pull/5299))
- Renaming or moving a connection on the Mac during a sync could undo the change the sync brought in. ([#5299](https://github.com/TableProApp/TablePro/pull/5299))
- A PostgreSQL structure change or structure sync could not turn a serial or plain column into an identity column. ([#5303](https://github.com/TableProApp/TablePro/pull/5303))
- Closing a window over a cell editor holding a value its column refuses lost the text without asking. ([#5303](https://github.com/TableProApp/TablePro/pull/5303))
- A PostgreSQL query outside a transaction lost what its functions wrote when it returned more rows than the cap. ([#5303](https://github.com/TableProApp/TablePro/pull/5303))
- Copy To no longer lets two selected views or routines claim one target object, or a MySQL function replace a procedure. ([#5311](https://github.com/TableProApp/TablePro/pull/5311))
- Copy To now says which target triggers replacing a table removes. ([#5311](https://github.com/TableProApp/TablePro/pull/5311))
- Copy To no longer overwrites a routine or trigger whose target list it could not read. ([#5311](https://github.com/TableProApp/TablePro/pull/5311))
- Copy To under Skip and continue no longer writes rows or triggers into a table whose CREATE failed. ([#5311](https://github.com/TableProApp/TablePro/pull/5311))
- A SQL Server dump restored sql_variant bytes as text when a text value shared their INSERT. ([#5317](https://github.com/TableProApp/TablePro/pull/5317))
- Show Structure opened the table's data, or a same-named table in another database. ([#5324](https://github.com/TableProApp/TablePro/pull/5324))
- Export ticked the wrong tables when the selection spanned more than one schema. ([#5324](https://github.com/TableProApp/TablePro/pull/5324))
- Table menu commands could act on a different table than the one highlighted in the sidebar. ([#5324](https://github.com/TableProApp/TablePro/pull/5324))
- Stop could do nothing to an Elasticsearch query run right after an export on the same connection. ([#5331](https://github.com/TableProApp/TablePro/pull/5331))
- In a MongoDB query tab, updateOne without an operator such as $set erased the rest of the document. ([#5369](https://github.com/TableProApp/TablePro/pull/5369))
- In a MongoDB query tab, updateOne and replaceOne ignored sort and could change the wrong document. ([#5369](https://github.com/TableProApp/TablePro/pull/5369))
- In a MongoDB query tab, dropIndexes dropped every index even when you named the ones to drop. ([#5369](https://github.com/TableProApp/TablePro/pull/5369))
- In a MongoDB query tab, findOneAndDelete could pick the wrong document when sorting on several fields. ([#5369](https://github.com/TableProApp/TablePro/pull/5369))
- Scanning a project mixed up the SSH server and the database server in a `+ssh` address with a login. ([#5373](https://github.com/TableProApp/TablePro/pull/5373))
- `mongodb+srv+ssh://` imported as a plain connection instead of saying that SRV does not work through a tunnel. ([#5373](https://github.com/TableProApp/TablePro/pull/5373))
- Importing `rediss+ssh://`, `etcds+ssh://` or another TLS address with `+ssh` turned TLS off without saying so. ([#5373](https://github.com/TableProApp/TablePro/pull/5373))
- `ssl=false` in a `rediss://` or other TLS address was ignored. ([#5373](https://github.com/TableProApp/TablePro/pull/5373))
- A write still ran when Safe Mode became Read-Only while its confirmation or Touch ID prompt was open. ([#5374](https://github.com/TableProApp/TablePro/pull/5374))
- Cancel Query in the Server Dashboard could stop a newer query than the one you confirmed. ([#5374](https://github.com/TableProApp/TablePro/pull/5374))
- Read-Only still let you send live messages, terminate sessions and cancel queries in the Server Dashboard. ([#5374](https://github.com/TableProApp/TablePro/pull/5374))
- On iPhone, tapping a row in a table or a query result crashed the app. ([#5376](https://github.com/TableProApp/TablePro/pull/5376))
- MCP and assistant reads of large values held the whole reply on R2 SQL, Elasticsearch, Typesense, Qdrant and Firestore. ([#5382](https://github.com/TableProApp/TablePro/pull/5382))
- MCP and assistant reads of InfluxQL results and sorted DynamoDB tables held every row in memory before cutting them. ([#5382](https://github.com/TableProApp/TablePro/pull/5382))
- A Firestore query that failed partway through its reply showed the rows before the failure as the whole result. ([#5382](https://github.com/TableProApp/TablePro/pull/5382))
- Cloudflare D1, libSQL and Turso: a column could not be renamed in Structure. ([#5384](https://github.com/TableProApp/TablePro/pull/5384))
- ClickHouse: turning off Allow NULL or clearing a column's comment had no effect. ([#5384](https://github.com/TableProApp/TablePro/pull/5384))
- Oracle: saving a change to a column in Structure could fail because of a trailing semicolon. ([#5384](https://github.com/TableProApp/TablePro/pull/5384))
- Compare & Sync offered Sequence as an object to compare, but never compared any. ([#5384](https://github.com/TableProApp/TablePro/pull/5384))
- Compare & Sync could overwrite a column's comment on the target while comments were ignored. ([#5384](https://github.com/TableProApp/TablePro/pull/5384))
- Teradata: renaming a column dropped the type, NULL, default and comment changes saved with it. ([#5384](https://github.com/TableProApp/TablePro/pull/5384))
- Oracle, SQL Server and DuckDB: a changed column comment was not saved. ([#5384](https://github.com/TableProApp/TablePro/pull/5384))
- Trino and Presto: a change to Allow NULL on an existing column was dropped without a message. ([#5384](https://github.com/TableProApp/TablePro/pull/5384))
- ClickHouse and Databend: renaming a column and changing it in one save failed. ([#5384](https://github.com/TableProApp/TablePro/pull/5384))
- Import from AWS said it lists Redshift databases, which it never searched. ([#5385](https://github.com/TableProApp/TablePro/pull/5385))
- Export to File lost the path of a database file on an SSH server when the connection used a saved SSH profile. ([#5385](https://github.com/TableProApp/TablePro/pull/5385))
- A copied connection string left out the password when the connection has no user name, as on Redis. ([#5385](https://github.com/TableProApp/TablePro/pull/5385))
- Import from Other App stayed on "Reading connections…" forever when opened from the welcome window. ([#5385](https://github.com/TableProApp/TablePro/pull/5385))
- A copied connection string named localhost instead of the server for libSQL, Turso and Cloudflare D1. ([#5385](https://github.com/TableProApp/TablePro/pull/5385))
- Copy Connection String and Copy URL gave addresses that TablePro could not open, or that led to another server. ([#5385](https://github.com/TableProApp/TablePro/pull/5385))
- A picture in AI Chat wasn't sent when the message also had an @ item, and was lost in Edit Message. ([#5386](https://github.com/TableProApp/TablePro/pull/5386))
- Gemini never received pictures from AI Chat, and ChatGPT didn't let you add one. ([#5386](https://github.com/TableProApp/TablePro/pull/5386))
- Two MCP clients with the same token could end or replace each other's subscriptions. ([#5386](https://github.com/TableProApp/TablePro/pull/5386))
- MCP clients weren't told when a connection was renamed, blocked or allowed, or when the project changed. ([#5386](https://github.com/TableProApp/TablePro/pull/5386))
- Elasticsearch, InfluxDB, SurrealDB, Typesense and Weaviate never sent the client certificate you chose. ([#5388](https://github.com/TableProApp/TablePro/pull/5388))
- InfluxDB ignored the chosen CA certificate, so a server with a private CA could not be checked. ([#5388](https://github.com/TableProApp/TablePro/pull/5388))
- Teradata connections had client certificate fields that did nothing. ([#5388](https://github.com/TableProApp/TablePro/pull/5388))
- Elasticsearch refused every `_bulk` and `_msearch` request sent from the editor. ([#5388](https://github.com/TableProApp/TablePro/pull/5388))
- Changing a user warned that it was your own account when only the name matched and the host did not. ([#5389](https://github.com/TableProApp/TablePro/pull/5389))
- New User refused a MySQL or MariaDB user whose name was already used with a different host. ([#5389](https://github.com/TableProApp/TablePro/pull/5389))
- Typesense keys limited to some collections showed no privileges in Users & Roles. ([#5389](https://github.com/TableProApp/TablePro/pull/5389))
- A new Typesense API key was never shown, so it could not be used. ([#5389](https://github.com/TableProApp/TablePro/pull/5389))
- An Elasticsearch `_bulk` request with refused documents counted as a success, so the next statement still ran. ([#5390](https://github.com/TableProApp/TablePro/pull/5390))
- Rows in the History sidebar were centered, and its day titles touched the edge of the sidebar. ([#5393](https://github.com/TableProApp/TablePro/pull/5393))
- Exporting a Kafka topic only saved its newest 100 messages. ([#5395](https://github.com/TableProApp/TablePro/pull/5395))
- Copying more than 50,000 rows as CSV, JSON, Markdown or SQL left out the rest without saying so. ([#5395](https://github.com/TableProApp/TablePro/pull/5395))
- Pasting a very long block of cells copied from a grid added rows instead of filling the cells. ([#5395](https://github.com/TableProApp/TablePro/pull/5395))
- Browsing Redis over MCP with a filter Redis can't run returned every key. ([#5395](https://github.com/TableProApp/TablePro/pull/5395))
- Filtering by a pattern on SQL Server, SQLite and others without regex searched for the pattern's text instead. ([#5395](https://github.com/TableProApp/TablePro/pull/5395))
- Edit Message in the Assistant deleted the message, every reply after it and your draft at once. ([#5462](https://github.com/TableProApp/TablePro/pull/5462))
- Closing a terminal tab or its window, or quitting, stopped a running command or script without asking. ([#5462](https://github.com/TableProApp/TablePro/pull/5462))
- On iPhone and iPad, a filter that matched no rows said the table was empty. ([#5464](https://github.com/TableProApp/TablePro/pull/5464))
- A running query tab showed a second Stop in the status bar, named Cancel Query. ([#5471](https://github.com/TableProApp/TablePro/pull/5471))
- On iPhone and iPad, Go to Page ignored 0 and opened the last page when the number was too high. ([#5474](https://github.com/TableProApp/TablePro/pull/5474))
- On iPhone and iPad, the NULL, Roll Back and Commit buttons were too small to tap reliably. ([#5474](https://github.com/TableProApp/TablePro/pull/5474))
- On iPhone and iPad, VoiceOver read every field of a row as "Value" instead of its column name. ([#5474](https://github.com/TableProApp/TablePro/pull/5474))
- SQL that couldn't be built was listed as a statement to review, with Save Changes still offered. ([#5481](https://github.com/TableProApp/TablePro/pull/5481))
- In Users & Roles, a failed refresh replaced the list with an error. ([#5485](https://github.com/TableProApp/TablePro/pull/5485))
- Copy Privileges From never said why a user's privileges couldn't be read. ([#5485](https://github.com/TableProApp/TablePro/pull/5485))
- Copy Privileges From left out users that the filter of the list was hiding. ([#5485](https://github.com/TableProApp/TablePro/pull/5485))
- On iPhone and iPad, built-in tags looked like buttons but did nothing when tapped. ([#5489](https://github.com/TableProApp/TablePro/pull/5489))
- On iPhone and iPad, selected rows in the grid were gray instead of the accent color. ([#5489](https://github.com/TableProApp/TablePro/pull/5489))
- A failed query or table load offered no way to try again, edit the filter or find the statement that failed. ([#5492](https://github.com/TableProApp/TablePro/pull/5492))
- On a table tab, a long error message cut off its own title. ([#5492](https://github.com/TableProApp/TablePro/pull/5492))
- Rows from an earlier run stayed under a slow or failed query with nothing to say they were old. ([#5492](https://github.com/TableProApp/TablePro/pull/5492))
- Canceling the question Safe Mode asks before a table opens showed an error. ([#5492](https://github.com/TableProApp/TablePro/pull/5492))
- The Chart view without a plan still showed a row count and page controls. ([#5492](https://github.com/TableProApp/TablePro/pull/5492))
- The choice after signing in to another sync account stayed dimmed when it couldn't load. ([#5498](https://github.com/TableProApp/TablePro/pull/5498))
- Stopping a key reset with a recovery key that didn't work showed no error until the sheet closed. ([#5498](https://github.com/TableProApp/TablePro/pull/5498))
- On iPhone and iPad, VoiceOver couldn't reach the cells of a table or copy a value from them. ([#5504](https://github.com/TableProApp/TablePro/pull/5504))
- On iPhone and iPad, cards hid the second column of a primary key made of several columns. ([#5504](https://github.com/TableProApp/TablePro/pull/5504))
- On iPhone and iPad, confirmations didn't name the row, connection, group or query they act on. ([#5505](https://github.com/TableProApp/TablePro/pull/5505))
- On iPhone and iPad, a failed reset of the sample database was titled as a failed open. ([#5505](https://github.com/TableProApp/TablePro/pull/5505))
- Database search and hiding a grid column failed on a ClickHouse table with an EPHEMERAL column. ([#5507](https://github.com/TableProApp/TablePro/pull/5507))
- Compare & Sync added a column before the one its expression uses, or dropped that one first. ([#5507](https://github.com/TableProApp/TablePro/pull/5507))
- Copy To and Compare & Sync made a ClickHouse MATERIALIZED, ALIAS or EPHEMERAL column an ordinary one. ([#5507](https://github.com/TableProApp/TablePro/pull/5507))
- A local terminal's window subtitle named the database connection instead of its folder or shell. ([#5508](https://github.com/TableProApp/TablePro/pull/5508))
- Find Next, Find Previous and Use Selection for Find did nothing in a terminal. ([#5508](https://github.com/TableProApp/TablePro/pull/5508))
- A terminal's output was covered by a message when its shell or client ended. ([#5508](https://github.com/TableProApp/TablePro/pull/5508))
- Opening a client or an SSH shell showed nothing until it started, and choosing it again started a second one. ([#5508](https://github.com/TableProApp/TablePro/pull/5508))
- A clicked libsql:// or d1:// link opened a connection without its server. ([#5509](https://github.com/TableProApp/TablePro/pull/5509))
- Pasting a libSQL address into a Local File connection left it on the file. ([#5509](https://github.com/TableProApp/TablePro/pull/5509))
- A password from a link was reused by other connections with the same credential profile. ([#5509](https://github.com/TableProApp/TablePro/pull/5509))
- A link could open a connection that was still on the server it had before you edited it. ([#5509](https://github.com/TableProApp/TablePro/pull/5509))
- A SQL export of a SQL Server table restored numbers and dates in a sql_variant column as text. ([#5511](https://github.com/TableProApp/TablePro/pull/5511))
- Editing a number or a date in a SQL Server sql_variant column stored the new value as text. ([#5511](https://github.com/TableProApp/TablePro/pull/5511))
- Copy as UPDATE could write the real value of a masked column that had an unsaved edit. ([#5512](https://github.com/TableProApp/TablePro/pull/5512))
- Pasting right after copying a large result, or values still loading, pasted what was on the clipboard before. ([#5512](https://github.com/TableProApp/TablePro/pull/5512))
- Copy as UPDATE could match other rows when a table has no unique key and some columns weren't loaded. ([#5512](https://github.com/TableProApp/TablePro/pull/5512))
- Undoing or discarding an edit in a column masked since then left the wrong value on screen. ([#5512](https://github.com/TableProApp/TablePro/pull/5512))
- Copy To and Compare & Sync made a SQL Server computed column an empty ordinary one. ([#5515](https://github.com/TableProApp/TablePro/pull/5515))
- Compare & Sync counted two SQL Server computed columns with different formulas as the same. ([#5515](https://github.com/TableProApp/TablePro/pull/5515))
- The View menu said Hide Connections when only one connection was open and no strip was shown. ([#5517](https://github.com/TableProApp/TablePro/pull/5517))
- Window > Move Tab to New Window was always dimmed in a connection window. ([#5517](https://github.com/TableProApp/TablePro/pull/5517))
- The routine debugger cut a failed run's message to one line. ([#5518](https://github.com/TableProApp/TablePro/pull/5518))
- Table Health and Team Library showed a failed refresh only as a gray icon, with no way to try again. ([#5518](https://github.com/TableProApp/TablePro/pull/5518))
- Generate Rows and the document editor had no way to try again when they couldn't load. ([#5518](https://github.com/TableProApp/TablePro/pull/5518))
- Back Up showed one database as if it were the whole server when the database list couldn't be read. ([#5519](https://github.com/TableProApp/TablePro/pull/5519))
- Copying rows from MongoDB or Redis showed an empty destination list when no other connection was open. ([#5519](https://github.com/TableProApp/TablePro/pull/5519))
- An SSH profile with an incomplete jump host did not say which jump host was the problem. ([#5520](https://github.com/TableProApp/TablePro/pull/5520))
- Save Filter closed without saving anything when the name was empty. ([#5521](https://github.com/TableProApp/TablePro/pull/5521))
- Preview Query in the filter bar opened a sheet with another name, WHERE Clause. ([#5521](https://github.com/TableProApp/TablePro/pull/5521))
- ClickHouse's Parts tab showed nothing while Optimize, Drop Partition or Detach Partition was running. ([#5522](https://github.com/TableProApp/TablePro/pull/5522))
- A definition that couldn't be reloaded kept its old text without saying so. ([#5522](https://github.com/TableProApp/TablePro/pull/5522))
- The inspector showed dashes for the size of a SQLite table and called the database engine "Library". ([#5523](https://github.com/TableProApp/TablePro/pull/5523))
- Type suggestions in the inspector didn't narrow as you typed. ([#5524](https://github.com/TableProApp/TablePro/pull/5524))
- OK in the inspector's set editor turned NULL into an empty value and dropped values outside the declared set. ([#5524](https://github.com/TableProApp/TablePro/pull/5524))
- A foreign key popover that couldn't read the other table hid the server's error and couldn't try again. ([#5524](https://github.com/TableProApp/TablePro/pull/5524))
- Source and Target in the Compare & Sync toolbar did nothing on macOS 13. ([#5525](https://github.com/TableProApp/TablePro/pull/5525))
- Saving a Compare & Sync script could fail without saying so. ([#5525](https://github.com/TableProApp/TablePro/pull/5525))
- The message for a query file that can't be found said it was deleted, even when it had only been moved. ([#5525](https://github.com/TableProApp/TablePro/pull/5525))
- Import from AWS said no databases were found when every region had failed. ([#5526](https://github.com/TableProApp/TablePro/pull/5526))
- A connection link's SSH details showed a stored code, such as sshAgent, instead of the method's name. ([#5526](https://github.com/TableProApp/TablePro/pull/5526))
- Settings > Plugins hid the Available list without a word when the plugin catalog couldn't be loaded. ([#5528](https://github.com/TableProApp/TablePro/pull/5528))
- On macOS 13, MCP Activity had no search, filters, export, refresh or Disconnect. ([#5528](https://github.com/TableProApp/TablePro/pull/5528))
- Install from File in Settings > Plugins did nothing when the chosen file couldn't be used. ([#5528](https://github.com/TableProApp/TablePro/pull/5528))
- Some failure alerts, such as a failed connect from Welcome, didn't say which connection or file they were about. ([#5530](https://github.com/TableProApp/TablePro/pull/5530))
- The alert after a failed connect from a link or the connection switcher didn't name the connection. ([#5531](https://github.com/TableProApp/TablePro/pull/5531))
- On iPad, the large column stayed blank while a connection opened or after it failed. ([#5532](https://github.com/TableProApp/TablePro/pull/5532))
- On iPhone and iPad, a failed connection offered only Try Again, with no way to edit the connection. ([#5532](https://github.com/TableProApp/TablePro/pull/5532))
- On iPhone and iPad, a dropped connection hid your tables, rows and query results behind an error. ([#5532](https://github.com/TableProApp/TablePro/pull/5532))
- On iPhone and iPad, a missing database was reported as "The table or column does not exist." ([#5533](https://github.com/TableProApp/TablePro/pull/5533))
- On iPhone and iPad, some failures were titled only "Error", and a tap on a chosen database file could remove it. ([#5533](https://github.com/TableProApp/TablePro/pull/5533))
- On iPhone and iPad, the empty Queries list pointed to a menu that iPhone doesn't have. ([#5534](https://github.com/TableProApp/TablePro/pull/5534))
- On iPhone and iPad, Command-F did nothing in the connection list, Queries and History. ([#5534](https://github.com/TableProApp/TablePro/pull/5534))
- On iPhone and iPad, a table with no columns to show gave a blank Structure page. ([#5534](https://github.com/TableProApp/TablePro/pull/5534))
- On iPhone and iPad, an import that failed or couldn't read its file offered nothing but a way out. ([#5535](https://github.com/TableProApp/TablePro/pull/5535))
- On iPhone and iPad, the lock screen symbol and the SQL keys stayed small at large text sizes. ([#5536](https://github.com/TableProApp/TablePro/pull/5536))
- On iPhone and iPad, a device list that failed to load had no way to try again. ([#5536](https://github.com/TableProApp/TablePro/pull/5536))
- On iPhone, the second table opened on a connection loaded forever and kept the processor busy. ([#5539](https://github.com/TableProApp/TablePro/pull/5539))
- Opening a query from Query History or Query Insights replaced the text of the query tab in front. ([#5540](https://github.com/TableProApp/TablePro/pull/5540))
- Counts of one read “1 rows”, “1 messages” or “1 users” in results, live messages, Users & Roles and other panes. ([#5540](https://github.com/TableProApp/TablePro/pull/5540))
- VoiceOver didn't say why a table's columns can't be reordered. ([#5541](https://github.com/TableProApp/TablePro/pull/5541))
- The question before deleting a connection didn't say that its query history on this Mac goes too. ([#5541](https://github.com/TableProApp/TablePro/pull/5541))
- The connection rail still animated after a scroll with Reduce Motion on. ([#5541](https://github.com/TableProApp/TablePro/pull/5541))
- A theme that couldn't be exported gave no message. ([#5541](https://github.com/TableProApp/TablePro/pull/5541))
- Copy Definition in Structure copied nothing for a column on SQLite, SQL Server and other databases. ([#5542](https://github.com/TableProApp/TablePro/pull/5542))
- Cmd-C did nothing in the results of a database search. ([#5542](https://github.com/TableProApp/TablePro/pull/5542))
- Many icon buttons, such as a tab's close button, were too small to click easily. ([#5543](https://github.com/TableProApp/TablePro/pull/5543))
- Deleted, pending and status text in tables was hard to read, in light and in dark. ([#5543](https://github.com/TableProApp/TablePro/pull/5543))
- NULL, row numbers and deleted text were hard to read in the built-in themes. ([#5543](https://github.com/TableProApp/TablePro/pull/5543))
- Some commands were only in a right-click menu. They're now also in the menu bar, a button or an Actions menu. ([#5544](https://github.com/TableProApp/TablePro/pull/5544))
- The sidebar and the Welcome window had no menu for the selected item. Both now have an Actions menu. ([#5544](https://github.com/TableProApp/TablePro/pull/5544))
- On iPhone and iPad, the Auto-Lock note read as if TablePro locks while you leave it open. ([#5545](https://github.com/TableProApp/TablePro/pull/5545))
- On iPhone and iPad, Run broke into letters and table rows ran off the screen at the largest text sizes. ([#5545](https://github.com/TableProApp/TablePro/pull/5545))
- On iPhone and iPad, row counts and run times ignored your language and region, and one row read 1 rows. ([#5545](https://github.com/TableProApp/TablePro/pull/5545))
- The Commit button of a Git folder and the SSL mode Required had the translation of another word. ([#5546](https://github.com/TableProApp/TablePro/pull/5546))
- Titles in Sync settings, Copy To and Get Started didn't line up, and a sorted column's title sat higher. ([#5552](https://github.com/TableProApp/TablePro/pull/5552))
- VoiceOver had no name for many lists and tables, the Structure pages and Open Quickly. ([#5552](https://github.com/TableProApp/TablePro/pull/5552))
- Some counts ignored your region's number format, such as 1000 rows beside 1.000. ([#5552](https://github.com/TableProApp/TablePro/pull/5552))
- Copy To… in the Database menu ticked every table instead of the ones selected in the sidebar. ([#5552](https://github.com/TableProApp/TablePro/pull/5552))
- The filter bar's SQL field kept suggesting the columns of the table open before. ([#5554](https://github.com/TableProApp/TablePro/pull/5554))
- Long translations ran out of the Copy To sheet and were cut in the filter bar. ([#5554](https://github.com/TableProApp/TablePro/pull/5554))
- Going back to a table tab could turn its sort around when both tables sorted by a column of the same name. ([#5554](https://github.com/TableProApp/TablePro/pull/5554))
- Database, Schema and Tables stayed in English in the sidebar, menus and forms. ([#5554](https://github.com/TableProApp/TablePro/pull/5554))
- The page count, the times in History and the count beside Tables were too pale to read on iPhone and iPad. ([#5555](https://github.com/TableProApp/TablePro/pull/5555))
- Manage Projects showed a bare number beside each project on iPhone and iPad. ([#5555](https://github.com/TableProApp/TablePro/pull/5555))
- Going back from a row, or saving it, replaced the rows with a spinner. ([#5558](https://github.com/TableProApp/TablePro/pull/5558))
- On the welcome screen, Skip covered New Connection…. ([#5558](https://github.com/TableProApp/TablePro/pull/5558))
- A narrow iPad window didn't show the table's name. ([#5558](https://github.com/TableProApp/TablePro/pull/5558))
- “Connected” cut a connection's name short in the list. ([#5558](https://github.com/TableProApp/TablePro/pull/5558))
- On iPad, the open row squeezed the table until its columns and title were cut off. ([#5558](https://github.com/TableProApp/TablePro/pull/5558))
- Delete Row… in the Data menu stayed dimmed while a row was open. ([#5558](https://github.com/TableProApp/TablePro/pull/5558))
- Tables looked ready to tap while an unsaved row edit held them. ([#5558](https://github.com/TableProApp/TablePro/pull/5558))
- Typing a number in a query suggested functions such as SHA1 and LOG10. ([#5559](https://github.com/TableProApp/TablePro/pull/5559))
- On macOS 13, icons in a selected row disappeared into the selection color. ([#5564](https://github.com/TableProApp/TablePro/pull/5564))
- Numbers in the SQL editor could take the color of strings. ([#5564](https://github.com/TableProApp/TablePro/pull/5564))
- Query results opened only four rows high until you dragged the divider. ([#5564](https://github.com/TableProApp/TablePro/pull/5564))
- On macOS 13, Copy To, Back Up Database and Restore could be too tall for the screen, hiding their buttons. ([#5564](https://github.com/TableProApp/TablePro/pull/5564))
- Query History and Query Insights said "1 rows". ([#5564](https://github.com/TableProApp/TablePro/pull/5564))
- The Keyword case setting cut its longer choices, so you could not tell them apart. ([#5564](https://github.com/TableProApp/TablePro/pull/5564))
- On macOS 13, choice tiles, such as those under Safety and in the setup guide, had their text cut. ([#5564](https://github.com/TableProApp/TablePro/pull/5564))
- Settings > Keyboard was cut at both edges in French, so command names could not be read. ([#5565](https://github.com/TableProApp/TablePro/pull/5565))
- Compare & Sync opened too small to show its mode switch and its Compare button. ([#5567](https://github.com/TableProApp/TablePro/pull/5567))
- Choosing a database in Compare & Sync and Copy To works from the keyboard, and has a Back button. ([#5568](https://github.com/TableProApp/TablePro/pull/5568))
- The row range under a table no longer counts a new row you haven't saved, as in "1-11 of 10 rows". ([#5569](https://github.com/TableProApp/TablePro/pull/5569))
- Generate Rows shows all ten preview rows instead of cutting the last one in half. ([#5569](https://github.com/TableProApp/TablePro/pull/5569))

### Security

- The Dameng login sent the password readable on the network. ([#5113](https://github.com/TableProApp/TablePro/pull/5113))
- An MCP subscription kept sending after its token expired. ([#5386](https://github.com/TableProApp/TablePro/pull/5386))
- A database link could open another saved connection and send the link's password to that server. ([#5392](https://github.com/TableProApp/TablePro/pull/5392))


## [0.92.1](https://github.com/TableProApp/TablePro/releases/tag/v0.92.1) - 2026-12-22 [CRITICAL]

### Changed

- DuckDB connections keep SQL from reaching other files. Turn on Allow File Access to read CSV or Parquet files. ([#5139](https://github.com/TableProApp/TablePro/pull/5139))
- SQL Server connections have a CA certificate field, which Verify CA requires and Verify Identity can use. ([#5139](https://github.com/TableProApp/TablePro/pull/5139))
- Run Ledger Plugins is off for every Beancount ledger after this update. Turn it on again for ledgers you trust. ([#5159](https://github.com/TableProApp/TablePro/pull/5159))

### Security

- External clients could reach files or change the database through statements the safety check read as harmless. ([#5139](https://github.com/TableProApp/TablePro/pull/5139))
- Comparing data with or copying tables from a ClickHouse server could crash the app. ([#5139](https://github.com/TableProApp/TablePro/pull/5139))
- MySQL and MariaDB Verify Identity skipped the host name check on a direct 127.0.0.1 or ::1 connection. ([#5139](https://github.com/TableProApp/TablePro/pull/5139))
- Switching to an attached DuckDB database could land in a schema of the same name in the open file. ([#5139](https://github.com/TableProApp/TablePro/pull/5139))
- Turning off a DynamoDB stream or changing a table's encryption key skipped the confirmation other removals get. ([#5139](https://github.com/TableProApp/TablePro/pull/5139))
- A DuckDB connection's Database File could name a PostgreSQL server or a web address instead of a file. ([#5139](https://github.com/TableProApp/TablePro/pull/5139))
- A SQL Server database name in brackets could run extra statements when TablePro switched to it. ([#5139](https://github.com/TableProApp/TablePro/pull/5139))
- A MySQL or MariaDB server that dropped the connection during a schema load could crash the app. ([#5139](https://github.com/TableProApp/TablePro/pull/5139))
- A MySQL or MariaDB host from a link or an import could set client options, such as a command run at sign-in. ([#5139](https://github.com/TableProApp/TablePro/pull/5139))
- A DuckDB file could run its own SQL when opened, by naming macros after DuckDB's built-in functions. ([#5139](https://github.com/TableProApp/TablePro/pull/5139))
- Outside callers could get Neo4j file reads or destructive statements past their limits with odd characters or APOC. ([#5139](https://github.com/TableProApp/TablePro/pull/5139))
- Import SQL into DuckDB or SQLite, and restoring a DuckDB folder, could let the file reach files outside the database. ([#5139](https://github.com/TableProApp/TablePro/pull/5139))
- A linked SQL folder's Git repository could run a command when TablePro refreshed its Git status. ([#5139](https://github.com/TableProApp/TablePro/pull/5139))
- A PostgreSQL client key path from an imported connection could load a library into TablePro. ([#5139](https://github.com/TableProApp/TablePro/pull/5139))
- A view in a DuckDB file could turn on logging or profiling and write to any file the user can write. ([#5139](https://github.com/TableProApp/TablePro/pull/5139))
- External clients could hide a statement from the safety check with spellings some databases read their own way. ([#5139](https://github.com/TableProApp/TablePro/pull/5139))
- Cassandra Verify Identity on a host name checked the certificate only against the address DNS returned. ([#5139](https://github.com/TableProApp/TablePro/pull/5139))
- A view, macro or trigger in a DuckDB file could read or write files outside the database when you browsed it. ([#5139](https://github.com/TableProApp/TablePro/pull/5139))
- SQL Server Verify CA without a CA certificate accepted any server that held a public certificate. ([#5139](https://github.com/TableProApp/TablePro/pull/5139))
- Verify CA in SurrealDB, Weaviate, Elasticsearch, Typesense, Neo4j, Memcached and SAP HANA could trust any public CA. ([#5139](https://github.com/TableProApp/TablePro/pull/5139))
- Outside callers could run Redis module scripts, and drop a search index or run a disguised command unasked. ([#5139](https://github.com/TableProApp/TablePro/pull/5139))
- A read-only outside caller could mint an Elasticsearch token, and an alias request could drop an index unasked. ([#5139](https://github.com/TableProApp/TablePro/pull/5139))
- With Python Beancount 2, a ledger could run a Python file beside it with Run Ledger Plugins off. ([#5139](https://github.com/TableProApp/TablePro/pull/5139))
- DuckDB file access and Beancount ledger plugins could stay on after a connection moved to another file. ([#5159](https://github.com/TableProApp/TablePro/pull/5159))


## [0.92.0](https://github.com/TableProApp/TablePro/releases/tag/v0.92.0) - 2026-12-21

Cell editors, value windows, the inspector and object sheets use standard macOS controls, with dates in the system date field.
Structure shows a PostgreSQL table's owner and privileges, and its DDL keeps grants, policies, inheritance and constraint names.
Triggers edited on the Structure view now wait for Save Changes with the table's other changes.
Failure alerts name what failed and offer a fix, and connect questions are asked in the connection window.
The SQL editor uses the macOS find bar; typed regular expressions are gone, and Insert Pattern covers common ones.
The Assistant is a transcript in standard macOS controls and suggests questions built from your tables.

### Added

- A new Assistant conversation suggests three questions, built from the connection's tables once they load. ([#4963](https://github.com/TableProApp/TablePro/pull/4963))
- The Assistant can remember your answer on sending data to the provider, as the connection's synced AI Policy. ([#4963](https://github.com/TableProApp/TablePro/pull/4963))
- Sync settings show each sync choice with what it does while sync is off. ([#4971](https://github.com/TableProApp/TablePro/pull/4971))
- Data files with rows of a different field count show a notice over the grid with Show These Rows. ([#4971](https://github.com/TableProApp/TablePro/pull/4971))
- Acknowledgements has a search field, and license texts wrap to the window. ([#4971](https://github.com/TableProApp/TablePro/pull/4971))
- The Keyboard pane can list only customized shortcuts, and Manage Themes previews each theme's editor colors. ([#4971](https://github.com/TableProApp/TablePro/pull/4971))
- Structure shows a PostgreSQL table's privileges and owner, and opens a grantee in Users & Roles. ([#4976](https://github.com/TableProApp/TablePro/pull/4976))
- A PostgreSQL table's DDL includes its owner and grants; View > Include Owner and Privileges leaves them out. ([#4976](https://github.com/TableProApp/TablePro/pull/4976))

### Changed

- Link, host key and consent prompts show what they approve in a text box, and Return approves nothing. ([#4961](https://github.com/TableProApp/TablePro/pull/4961))
- A failed query shows its kind and the server's message in the results, and Fix with AI only for errors in the SQL. ([#4961](https://github.com/TableProApp/TablePro/pull/4961))
- Quit and Disconnect with unsaved edits ask Save, Don't Save or Cancel, as closing a window does. ([#4961](https://github.com/TableProApp/TablePro/pull/4961))
- Reconnecting and open transaction notices sit at the top of the content, and errors and warnings use different symbols. ([#4961](https://github.com/TableProApp/TablePro/pull/4961))
- Result Charts and Query Insights on Free show a plain unavailable page with Buy a License. ([#4961](https://github.com/TableProApp/TablePro/pull/4961))
- A damaged query history shows a notice in the Welcome window instead of an alert at launch. ([#4961](https://github.com/TableProApp/TablePro/pull/4961))
- Failure alerts name what failed, offer a fix as a button when there is one, and keep codes and SQLSTATE in Show Details. ([#4961](https://github.com/TableProApp/TablePro/pull/4961))
- A linked SQL file changed on disk reloads by itself when the tab has no edits, and a renamed one is followed. ([#4961](https://github.com/TableProApp/TablePro/pull/4961))
- The connect password prompt is a sheet with Remember in Keychain, and a wrong password asks again in place. ([#4961](https://github.com/TableProApp/TablePro/pull/4961))
- SSH passphrase and verification code prompts open as sheets and no longer block other windows. ([#4961](https://github.com/TableProApp/TablePro/pull/4961))
- Confirming a command you chose, such as Roll Back or Delete All Rows, takes Return; Don't Save still does not. ([#4961](https://github.com/TableProApp/TablePro/pull/4961))
- Export Connections uses the save panel, and the connection editor edits tags and attached files in place. ([#4962](https://github.com/TableProApp/TablePro/pull/4962))
- A missing driver or an expired sign-in is now asked about in the connection window, not an alert. ([#4962](https://github.com/TableProApp/TablePro/pull/4962))
- Typing @ in the Assistant lists names that start with what you typed first, and attaches the pick as a token. ([#4963](https://github.com/TableProApp/TablePro/pull/4963))
- The Assistant's messages, tool cards, code blocks and message field now use the standard macOS controls. ([#4963](https://github.com/TableProApp/TablePro/pull/4963))
- Apply to Editor in an Assistant walkthrough applies at once; Undo takes it back. ([#4963](https://github.com/TableProApp/TablePro/pull/4963))
- Array values edit as a list you reorder by dragging, with NULL per element on its right-click menu. ([#4964](https://github.com/TableProApp/TablePro/pull/4964))
- Value popovers name the column and its type, and JSON and SVG ones open their window by drag or Open in Window. ([#4964](https://github.com/TableProApp/TablePro/pull/4964))
- Inspector fields show the database's type name, size to their value, and keep Expand and Open in Window in one menu. ([#4964](https://github.com/TableProApp/TablePro/pull/4964))
- Date and time cells edit in the system date field with seconds, in the value's own time zone. ([#4964](https://github.com/TableProApp/TablePro/pull/4964))
- Set Cells to Value and Fill Column open one Set Value sheet with the column's own editor, and NULL where it applies. ([#4964](https://github.com/TableProApp/TablePro/pull/4964))
- Value windows are titled by their column, show the table and row, and switch views from the toolbar. ([#4964](https://github.com/TableProApp/TablePro/pull/4964))
- Grid and tab context menus show only the commands that apply, and no longer list keyboard shortcuts. ([#4966](https://github.com/TableProApp/TablePro/pull/4966))
- The query parameters panel has a Run button and starts each parameter with the type of the column it is compared with. ([#4966](https://github.com/TableProApp/TablePro/pull/4966))
- In Filter Schemas and Filter Databases a check means shown, as in Filter by Value; Select All checks every name. ([#4966](https://github.com/TableProApp/TablePro/pull/4966))
- Open Quickly, Jump to Column and the recent tab switcher show results in a system list. ([#4966](https://github.com/TableProApp/TablePro/pull/4966))
- The SQL editor uses the macOS find bar, which counts matches and replaces all matches as one undo step. ([#4966](https://github.com/TableProApp/TablePro/pull/4966))
- The inspector shows an object's details on object, function, type and diagram tabs, and Edit Comment focuses it. ([#4967](https://github.com/TableProApp/TablePro/pull/4967))
- Object source, DDL, trigger and type definitions have no toolbar; File > Save As and Open in New Query Tab take them. ([#4967](https://github.com/TableProApp/TablePro/pull/4967))
- Database object sheets share one layout, size to their content, and can be resized. ([#4967](https://github.com/TableProApp/TablePro/pull/4967))
- Table Maintenance runs in its sheet with progress and a result, and its button names the run, as Run VACUUM. ([#4967](https://github.com/TableProApp/TablePro/pull/4967))
- Save Query shows the statement it saves and always offers a folder; sequence and role choices are large buttons. ([#4967](https://github.com/TableProApp/TablePro/pull/4967))
- Triggers created, edited or dropped on the Structure view now wait for Save Changes with the table's other changes. ([#4968](https://github.com/TableProApp/TablePro/pull/4968))
- Column types are typed in one field with the engine's and the database's types suggested, User-Defined first. ([#4968](https://github.com/TableProApp/TablePro/pull/4968))
- Version History shows each version's time under its day, with Split and Unified in View > Changes. ([#4968](https://github.com/TableProApp/TablePro/pull/4968))
- Show All Tables lists Name, Kind, Rows and Size, and Indexes and Comment where the database has them. ([#4968](https://github.com/TableProApp/TablePro/pull/4968))
- Chart options, Live Messages payloads and staged ER edits now sit in the inspector. ([#4968](https://github.com/TableProApp/TablePro/pull/4968))
- Adding a column or foreign key in the ER diagram now edits it in the inspector, and views can be hidden. ([#4968](https://github.com/TableProApp/TablePro/pull/4968))
- Copy To and Remove Duplicate Rows pick from one searchable checklist, and export object symbols are no longer colored. ([#4971](https://github.com/TableProApp/TablePro/pull/4971))
- Data files, Compare & Sync, the theme editor, MCP Activity and Acknowledgements fill their windows to the top edge. ([#4971](https://github.com/TableProApp/TablePro/pull/4971))
- Split, Merge, Rename and Import into Table in a data file ask in small sheets, and Split and Merge preview the result. ([#4971](https://github.com/TableProApp/TablePro/pull/4971))
- Comparison options and Save Comparison open as sheets, and MCP Activity switches views from its toolbar. ([#4971](https://github.com/TableProApp/TablePro/pull/4971))
- Compare & Sync's toolbar holds the pair, the mode, the filter and Compare or Apply; the rest is in Database > Compare. ([#4971](https://github.com/TableProApp/TablePro/pull/4971))
- Account and key sheets size to their content, and a reset is stopped with Stop Reset. ([#4971](https://github.com/TableProApp/TablePro/pull/4971))
- Team Library notes after a publish show in the Welcome window and over saved queries, not in an alert. ([#4971](https://github.com/TableProApp/TablePro/pull/4971))
- Deleting a data file column no longer asks first; Edit > Undo brings it back. ([#4971](https://github.com/TableProApp/TablePro/pull/4971))
- The iPhone and iPad app is smaller to download and install. ([#5003](https://github.com/TableProApp/TablePro/pull/5003))

### Removed

- The SQL editor's find takes no typed regular expression; Insert Pattern in the find field covers common patterns. ([#4966](https://github.com/TableProApp/TablePro/pull/4966))
- The Edit Comment sheet is gone; a comment is edited in the inspector. ([#4967](https://github.com/TableProApp/TablePro/pull/4967))

### Fixed

- The Assistant cut off a long statement it asked you to approve, and Return ran a destructive one. ([#4960](https://github.com/TableProApp/TablePro/pull/4960))
- Column commands in a data file's header menu were unavailable until you selected a cell. ([#4960](https://github.com/TableProApp/TablePro/pull/4960))
- The row inspector staged JSON that did not parse, and a PHP value had no room for its tree. ([#4960](https://github.com/TableProApp/TablePro/pull/4960))
- Return took the risky choice in team key word checks, a data file reload and a Sign Out that loses data. ([#4960](https://github.com/TableProApp/TablePro/pull/4960))
- Clicking outside a JSON, date, binary or SVG cell editor threw away what you typed. ([#4960](https://github.com/TableProApp/TablePro/pull/4960))
- A query error left by a lost connection stayed after the connection came back. ([#4960](https://github.com/TableProApp/TablePro/pull/4960))
- The Assistant stopped following a long reply as it streamed in, and its model menu did not mark the model in use. ([#4960](https://github.com/TableProApp/TablePro/pull/4960))
- The Assistant did not say when a tool call failed or was rejected, or show the database's error. ([#4960](https://github.com/TableProApp/TablePro/pull/4960))
- Users & Roles did not fit a 900 by 640 window. ([#4960](https://github.com/TableProApp/TablePro/pull/4960))
- PostgreSQL errors printed the caret under the wrong word and could repeat DETAIL. ([#4961](https://github.com/TableProApp/TablePro/pull/4961))
- An Assistant walkthrough showed raw JSON above the suggested change. ([#4963](https://github.com/TableProApp/TablePro/pull/4963))
- A provider error in the Assistant showed more than once, and a stopped reply did not say it was stopped. ([#4963](https://github.com/TableProApp/TablePro/pull/4963))
- The foreign key preview showed empty space above and below the referenced row. ([#4964](https://github.com/TableProApp/TablePro/pull/4964))
- A new value picked for a timestamptz cell was saved in the server's session time zone, not the one it was picked in. ([#4964](https://github.com/TableProApp/TablePro/pull/4964))
- Autocomplete showed sequences and materialized views as tables, and Open Quickly showed sequences as tables. ([#4966](https://github.com/TableProApp/TablePro/pull/4966))
- A failed Git pull or push hid Git's message under Show Details and offered no way to try again. ([#4967](https://github.com/TableProApp/TablePro/pull/4967))
- The file conflict sheet drew your own changes in red as if they were deleted. ([#4967](https://github.com/TableProApp/TablePro/pull/4967))
- A materialized view in Show All Tables was listed as a table. ([#4968](https://github.com/TableProApp/TablePro/pull/4968))
- The Support window's title did not match the menu item that opened it. ([#4971](https://github.com/TableProApp/TablePro/pull/4971))
- Column Statistics showed 0% for a value found in under half a percent of the rows. ([#4971](https://github.com/TableProApp/TablePro/pull/4971))
- Users & Roles could not show or edit the MAINTAIN privilege on PostgreSQL 17 and later. ([#4976](https://github.com/TableProApp/TablePro/pull/4976))
- A PostgreSQL table's DDL lost constraint names and foreign keys, and its NOT VALID checks broke a restore. ([#4976](https://github.com/TableProApp/TablePro/pull/4976))
- Deleting or editing a trigger could act on one the Filter field hid. ([#4976](https://github.com/TableProApp/TablePro/pull/4976))
- A PostgreSQL table's DDL left out row-level security, policies, rules, the replica identity and storage settings. ([#4976](https://github.com/TableProApp/TablePro/pull/4976))
- Filtering a Structure list or results by value, or sorting Structure columns, renumbered the rows. ([#4976](https://github.com/TableProApp/TablePro/pull/4976))
- Copied PostgreSQL table DDL created its sequences and enum types in the current schema, not the table's. ([#4976](https://github.com/TableProApp/TablePro/pull/4976))
- PostgreSQL table DDL left out the grants on an identity column's sequence and reset its start, step and bounds. ([#4978](https://github.com/TableProApp/TablePro/pull/4978))
- A PostgreSQL table that inherits from another was written as a table of its own, in its DDL and in SQL exports. ([#4978](https://github.com/TableProApp/TablePro/pull/4978))
- Backups, Claude Agent, tunnels and connect scripts missed tools a Terminal finds, such as keg-only clients. ([#5002](https://github.com/TableProApp/TablePro/pull/5002))
- Oracle accounts on a 10G password verifier could not log in, as on 11g with case-sensitive logons turned off. ([#5006](https://github.com/TableProApp/TablePro/pull/5006))
- Logins to Oracle 11.2.0.1 failed with ORA-01017 even with the right password. ([#5006](https://github.com/TableProApp/TablePro/pull/5006))


## [0.91.1](https://github.com/TableProApp/TablePro/releases/tag/v0.91.1) - 2026-12-15

### Added

- A foreign key field in the inspector has Go to, which opens the row it points at. ([#4898](https://github.com/TableProApp/TablePro/pull/4898))
- On iPhone and iPad, a connection can carry several tags and an environment, as on the Mac. ([#4903](https://github.com/TableProApp/TablePro/pull/4903))
- Settings search finds individual settings by name or description and scrolls to the one you pick. ([#4904](https://github.com/TableProApp/TablePro/pull/4904))
- Set Up TablePro offers Sign In and usage data pages, and an empty Welcome window lists first steps under Get Started. ([#4907](https://github.com/TableProApp/TablePro/pull/4907))
- On iPad, the menu bar has New Connection, Find, Query, Data and Help commands with the Mac's names and shortcuts. ([#4909](https://github.com/TableProApp/TablePro/pull/4909))
- On iPhone and iPad, tap a column header to sort, use its menu to sort by several columns, and drag its edge to resize. ([#4909](https://github.com/TableProApp/TablePro/pull/4909))
- On iPhone and iPad, filters turn off one by one, match all or any, and take a WHERE clause on SQL with Safe Mode off. ([#4909](https://github.com/TableProApp/TablePro/pull/4909))
- A pending changes bar above the status bar lists unsaved edits and staged drops, with Review, Discard and Save. ([#4911](https://github.com/TableProApp/TablePro/pull/4911))
- The grid's right-click menu shows the keyboard shortcut of each command. ([#4911](https://github.com/TableProApp/TablePro/pull/4911))
- Review Changes can save grid edits with Save Changes. ([#4911](https://github.com/TableProApp/TablePro/pull/4911))
- Settings > Plugins lists registry plugins you don't have under Available, each with Install. ([#4912](https://github.com/TableProApp/TablePro/pull/4912))
- Drop a SQL file on the SQL import sheet to switch to it, and retry a failed table list in Export with Try Again. ([#4915](https://github.com/TableProApp/TablePro/pull/4915))
- Drop a file on any import or restore sheet to use it. ([#4916](https://github.com/TableProApp/TablePro/pull/4916))
- Settings > Account offers Use TablePro's Server when signed out on a company server. ([#4917](https://github.com/TableProApp/TablePro/pull/4917))
- The connection form says under Host, Port and Database what each is for. ([#4941](https://github.com/TableProApp/TablePro/pull/4941))
- Help > Getting Started opens the Quickstart guide. ([#4941](https://github.com/TableProApp/TablePro/pull/4941))
- A one-time tip on the first staged edit says it reaches the database only when you click Save. ([#4942](https://github.com/TableProApp/TablePro/pull/4942))
- A new row marks the columns it needs a value for, and an import into one table offers to open it. ([#4943](https://github.com/TableProApp/TablePro/pull/4943))
- An empty table offers Add Row and Import Data, and a filter that matches nothing offers Clear Filter. ([#4943](https://github.com/TableProApp/TablePro/pull/4943))
- The Data menu sorts by the selected cell's column and deletes the selected rows of a table. ([#4943](https://github.com/TableProApp/TablePro/pull/4943))
- Set Value > No Value (NULL) has a default shortcut, Option-Command-N. ([#4944](https://github.com/TableProApp/TablePro/pull/4944))
- Team Library connections bring their kubectl or AWS SSM tunnel command, and each change waits for your approval. ([#4945](https://github.com/TableProApp/TablePro/pull/4945))
- Pick an AWS SSM tunnel's target by EC2 tag, so a bastion that gets replaced keeps working. ([#4945](https://github.com/TableProApp/TablePro/pull/4945))
- Database > Edit Connection… opens the current connection's settings from its window. ([#4946](https://github.com/TableProApp/TablePro/pull/4946))
- Without a license, the Welcome window shows Support TablePro and the toolbar a heart that opens it. ([#5025](https://github.com/TableProApp/TablePro/pull/5025))

### Changed

- The toolbar centres the database, schema and connection status, and adds a view switcher, Run and Stop. ([#4897](https://github.com/TableProApp/TablePro/pull/4897))
- Menus regrouped into new Navigate and Data menus, and Command-9 now selects the last tab. ([#4897](https://github.com/TableProApp/TablePro/pull/4897))
- The status bar shows status only; Columns, Filter, Highlight Rules and Auto Refresh moved to menus and the toolbar. ([#4897](https://github.com/TableProApp/TablePro/pull/4897))
- The inspector's Fields and JSON switcher sits at its top. ([#4898](https://github.com/TableProApp/TablePro/pull/4898))
- Results show Run before the first run, and a statement that changes data says how many rows it changed. ([#4898](https://github.com/TableProApp/TablePro/pull/4898))
- A query link asks on a dialog that shows the query, with Open in New Tab. ([#4898](https://github.com/TableProApp/TablePro/pull/4898))
- The query editor's bar is gone; its commands are in the toolbar, the Query menu and the editor's context menu. ([#4898](https://github.com/TableProApp/TablePro/pull/4898))
- The filter bar has Conditions and SQL modes, plus Key patterns on Redis, for tables and data files. ([#4898](https://github.com/TableProApp/TablePro/pull/4898))
- With a query tab in front, the toolbar names that tab's database and schema, and a pick moves the tab. ([#4898](https://github.com/TableProApp/TablePro/pull/4898))
- Filter by Value on a table tab adds an equals, IN or IS NULL condition to the filter bar. ([#4898](https://github.com/TableProApp/TablePro/pull/4898))
- The run confirmation fits its statements, and a Read-Only connection explains a refused statement in a notice. ([#4898](https://github.com/TableProApp/TablePro/pull/4898))
- New Connection opens as a sheet: choose the database first, then fill in the form, with Back to change it. ([#4900](https://github.com/TableProApp/TablePro/pull/4900))
- Projects opens as a sheet where you rename a project in place, reorder projects and delete them. ([#4900](https://github.com/TableProApp/TablePro/pull/4900))
- Import from URL is a page of the New Connection sheet, and it shows what it found before filling in the form. ([#4900](https://github.com/TableProApp/TablePro/pull/4900))
- Welcome to TablePro has Sort By and Tags menus, and each connection row shows its engine and where it lives. ([#4900](https://github.com/TableProApp/TablePro/pull/4900))
- Safe Mode is four choices plus a switch to ask for every statement, not only for changes. ([#4900](https://github.com/TableProApp/TablePro/pull/4900))
- The connection editor is a sheet with four tabs: General, Network, Safety and Advanced. ([#4900](https://github.com/TableProApp/TablePro/pull/4900))
- On iPhone and iPad, Add Connection starts with the database type, and SSL/TLS and SSH Tunnel open as pages. ([#4903](https://github.com/TableProApp/TablePro/pull/4903))
- On iPhone and iPad, an open connection shows Objects, Queries and History in a split view instead of tabs. ([#4903](https://github.com/TableProApp/TablePro/pull/4903))
- On iPhone and iPad, connection rows show the database type, environment, group and tags as plain text. ([#4903](https://github.com/TableProApp/TablePro/pull/4903))
- The MCP approval option Never Ask is now named Allow Without Asking. ([#4904](https://github.com/TableProApp/TablePro/pull/4904))
- Lists in Settings share add, remove and actions buttons, and edit with a double-click or Return. ([#4904](https://github.com/TableProApp/TablePro/pull/4904))
- Settings has 11 panes: Profiles move to Connections, Sidebar and Tabs to General, MCP to AI, and Extensions is Plugins. ([#4904](https://github.com/TableProApp/TablePro/pull/4904))
- Safe Mode menus use the connection editor's names: Off, Ask First, Ask with Touch ID or Password, Read-Only. ([#4907](https://github.com/TableProApp/TablePro/pull/4907))
- Connection windows name the connection while connecting or after it is lost, with error text under Details. ([#4907](https://github.com/TableProApp/TablePro/pull/4907))
- Pre-connect and post-disconnect scripts show in their own scrolling well in the run prompt. ([#4907](https://github.com/TableProApp/TablePro/pull/4907))
- Raw plan text follows View > Zoom In and Zoom Out and shares its size with the other code views. ([#4908](https://github.com/TableProApp/TablePro/pull/4908))
- JSON, Chart, Map, Output and Compare say why they have nothing to show and offer Show Data. ([#4908](https://github.com/TableProApp/TablePro/pull/4908))
- The Structure tab shows columns, indexes, foreign keys and checks as separate items, with a bar for unsaved changes. ([#4908](https://github.com/TableProApp/TablePro/pull/4908))
- Query plan step details open in the inspector, arrow keys walk the diagram, and an Analyze toggle reruns the plan. ([#4908](https://github.com/TableProApp/TablePro/pull/4908))
- Server Dashboard, Users & Roles, Query Insights and Table Health share one bar with Auto Refresh and Refresh. ([#4908](https://github.com/TableProApp/TablePro/pull/4908))
- Create Table opens as the Structure view in create mode, with the destination schema and a Create Table bar. ([#4908](https://github.com/TableProApp/TablePro/pull/4908))
- The ER diagram's floating controls are zoom, Reset Layout, Export and a Diagram Options menu. ([#4908](https://github.com/TableProApp/TablePro/pull/4908))
- On iPhone and iPad, Structure sits beside Data at the top of a table, and Settings sections take the Mac's pane names. ([#4909](https://github.com/TableProApp/TablePro/pull/4909))
- On iPhone, query results open in a sheet over the editor, and the row form saves from a bottom bar that counts changes. ([#4909](https://github.com/TableProApp/TablePro/pull/4909))
- In the cell editor, Return adds a line in a multi-line value and Command-Return commits the cell. ([#4911](https://github.com/TableProApp/TablePro/pull/4911))
- Prompts about unsaved grid edits offer Save, Cancel and Don't Save, and Save keeps the edits before going on. ([#4911](https://github.com/TableProApp/TablePro/pull/4911))
- Drop Database, Drop Schema, Drop Type and Edit Comment in the sidebar wait for Save, and Discard cancels them. ([#4911](https://github.com/TableProApp/TablePro/pull/4911))
- While a Read & Write or Full Access conversation is open, its connection's Safe Mode is at least Ask First. ([#4912](https://github.com/TableProApp/TablePro/pull/4912))
- Assistant levels are now Schema Only, Read & Write and Full Access, and each conversation keeps its own. ([#4912](https://github.com/TableProApp/TablePro/pull/4912))
- Settings lists MCP tokens while the MCP server is off, and MCP Activity says why its log is empty. ([#4912](https://github.com/TableProApp/TablePro/pull/4912))
- A query the Assistant runs shows its first rows under its card, with Open in Query Tab. ([#4912](https://github.com/TableProApp/TablePro/pull/4912))
- PostgreSQL query plans show a node's list and yes-or-no details as JSON, such as a Sort Key of ["id","name"]. ([#4913](https://github.com/TableProApp/TablePro/pull/4913))
- File > Back Up Database… and Restore Database… replace the Dump items, and end on the same result sheet as export. ([#4915](https://github.com/TableProApp/TablePro/pull/4915))
- Return no longer picks a side in conflict sheets or confirms Compare's Apply; Escape cancels. ([#4915](https://github.com/TableProApp/TablePro/pull/4915))
- Help lists Documentation, What's New, Set Up TablePro…, Open Sample Database, Keyboard Shortcuts and Report an Issue. ([#4915](https://github.com/TableProApp/TablePro/pull/4915))
- Past the device limit, sign-in lists your other devices as a step with Back, counted from your account. ([#4915](https://github.com/TableProApp/TablePro/pull/4915))
- Reset Sample Database… is on the sample connection's context menu, and Acknowledgements is a link in the About window. ([#4915](https://github.com/TableProApp/TablePro/pull/4915))
- Export, import, backup, restore, Copy To and Duplicate Database show progress and the result in the same sheet. ([#4916](https://github.com/TableProApp/TablePro/pull/4916))
- Transfer To is now part of Copy To, which can pair columns by hand and delete existing rows first. ([#4916](https://github.com/TableProApp/TablePro/pull/4916))
- Sign-in opens as a sheet over Settings > Account or Set Up TablePro, instead of a window of its own. ([#4917](https://github.com/TableProApp/TablePro/pull/4917))
- Use a Company Server says why an address is refused, and Cancel stops a sign-in waiting in the browser. ([#4917](https://github.com/TableProApp/TablePro/pull/4917))
- Query history and Search Database now live in the sidebar, in place of the drawer and the sheet. ([#4918](https://github.com/TableProApp/TablePro/pull/4918))
- Edits in a value window stay in the window until you close it or press Command-S, and Escape drops them. ([#4918](https://github.com/TableProApp/TablePro/pull/4918))
- Starred tables show in a Favorites section in Tables and Views, and favorite databases head the database menu. ([#4918](https://github.com/TableProApp/TablePro/pull/4918))
- The sidebar has Tables and Views, Queries, History and Search navigators, switched with Control-Command-1 to 4. ([#4918](https://github.com/TableProApp/TablePro/pull/4918))
- Every place that asks you to buy reads Buy a License, Settings > Account on Free too. ([#4921](https://github.com/TableProApp/TablePro/pull/4921))
- Safe Mode in the toolbar shows the connection's environment, and the window subtitle no longer repeats the database. ([#4922](https://github.com/TableProApp/TablePro/pull/4922))
- The toolbar's activity area fits its content, and a lost or failed connection there is a button that reconnects. ([#4922](https://github.com/TableProApp/TablePro/pull/4922))
- A downloaded update shows in the TablePro menu, Settings and one notification instead of a titlebar button. ([#4922](https://github.com/TableProApp/TablePro/pull/4922))
- The toolbar's activity area reads Connected on every engine, and a long query shows a spinner in its place. ([#4925](https://github.com/TableProApp/TablePro/pull/4925))
- The tab bar sits under the toolbar with a glass selection and hides with one tab; View > Always Show Tab Bar keeps it. ([#4927](https://github.com/TableProApp/TablePro/pull/4927))
- Buy a License tells checkout which account the app is signed in as, so it can warn when the browser uses another. ([#4937](https://github.com/TableProApp/TablePro/pull/4937))
- Escape in a connection form with no changes closes it at once. ([#4941](https://github.com/TableProApp/TablePro/pull/4941))
- With no connections saved, the welcome window's list offers New Connection…, Open Sample Database and Import buttons. ([#4941](https://github.com/TableProApp/TablePro/pull/4941))
- The setup guide offers the sample database first and counts only the steps on the path you pick. ([#4941](https://github.com/TableProApp/TablePro/pull/4941))
- New Connection lists the databases that need no install first, and describes PostgreSQL and SQLite in plain words. ([#4941](https://github.com/TableProApp/TablePro/pull/4941))
- A new sample connection is Music Store (Sample). ([#4941](https://github.com/TableProApp/TablePro/pull/4941))
- A new query tab's empty results say a table opens from the sidebar without writing a query. ([#4942](https://github.com/TableProApp/TablePro/pull/4942))
- Tips show the first time the action they explain happens, not after several repeats. ([#4942](https://github.com/TableProApp/TablePro/pull/4942))
- New Tab and Add Row are in the toolbar by default; Add Row shows on table tabs that take new rows. ([#4942](https://github.com/TableProApp/TablePro/pull/4942))
- With no tab open, the window offers New Query Tab and Open Table… buttons that show their shortcuts. ([#4942](https://github.com/TableProApp/TablePro/pull/4942))
- Filter operators read as words, the bar opens on Conditions, and text columns start on a contains that ignores case. ([#4943](https://github.com/TableProApp/TablePro/pull/4943))
- A failed save shows the database's message in the tab, not an alert, and the bar says the changes are unsaved. ([#4943](https://github.com/TableProApp/TablePro/pull/4943))
- Tunnel commands also find kubectl and aws in ~/.local/bin. ([#4945](https://github.com/TableProApp/TablePro/pull/4945))
- Switch Database… and Switch Schema… replace Open Database… and Open Schema…, and the sidebar field reads Filter Tables. ([#4946](https://github.com/TableProApp/TablePro/pull/4946))
- Save Query…, Delete All Rows… and Delete Table… replace Save as Favorite…, Truncate and Delete. ([#4946](https://github.com/TableProApp/TablePro/pull/4946))
- Tooltips on the toolbar, view switcher and sidebar navigator say what a click does. ([#4946](https://github.com/TableProApp/TablePro/pull/4946))
- NULL reads No Value (NULL) in Set Value and to VoiceOver, and the Structure column Nullable is now Allow NULL. ([#4946](https://github.com/TableProApp/TablePro/pull/4946))
- CSV import and export options use plain words, and line breaks are named by the system that uses them. ([#4946](https://github.com/TableProApp/TablePro/pull/4946))
- The filter, highlight rule and Join Builder operator menus show each operator's SQL under its name. ([#4947](https://github.com/TableProApp/TablePro/pull/4947))
- Editor tabs sit in a gray track, so the selected tab stands out in light mode. ([#4948](https://github.com/TableProApp/TablePro/pull/4948))
- Support TablePro moved from the Help menu to the TablePro menu, under one name for everyone. ([#5025](https://github.com/TableProApp/TablePro/pull/5025))

### Removed

- Removed the toolbar's Actions menu; its commands are in the menu bar. ([#4897](https://github.com/TableProApp/TablePro/pull/4897))
- The window-wide Agent mode and File > Session are gone; the Assistant beside the editor holds every conversation. ([#4912](https://github.com/TableProApp/TablePro/pull/4912))
- Help > Integrations and the sidebar's Support link are gone. ([#4915](https://github.com/TableProApp/TablePro/pull/4915))
- The one-time sign-in window at first launch is gone; Set Up TablePro's Sign In page offers sign-in instead. ([#4917](https://github.com/TableProApp/TablePro/pull/4917))

### Fixed

- Generate Rows, Build Join Query and Highlight Rules fit a short window, so their buttons stay on screen. ([#4897](https://github.com/TableProApp/TablePro/pull/4897))
- The inspector stayed blank when a table's info or a value failed to load. ([#4898](https://github.com/TableProApp/TablePro/pull/4898))
- Format Query did nothing without a connected session. ([#4898](https://github.com/TableProApp/TablePro/pull/4898))
- Welcome showed the first-run screen instead of an error when your connections could not be read. ([#4900](https://github.com/TableProApp/TablePro/pull/4900))
- Pressing Delete in Users & Roles staged a drop without asking. ([#4908](https://github.com/TableProApp/TablePro/pull/4908))
- On Free, the share sheet repeated its plan note under the wrong options and the Password field looked missing. ([#4919](https://github.com/TableProApp/TablePro/pull/4919))
- VoiceOver named many menus, pull-downs and tab bars by a symbol or not at all, and missed when a filter narrowed a list. ([#4920](https://github.com/TableProApp/TablePro/pull/4920))
- The toolbar said Reconnecting for a moment while a connection first opened. ([#4922](https://github.com/TableProApp/TablePro/pull/4922))
- VoiceOver read the toolbar's database, schema and status controls by their symbol names. ([#4922](https://github.com/TableProApp/TablePro/pull/4922))
- Buy a License while signed in checked out as a guest, so a plan paid with another email went to another account. ([#4923](https://github.com/TableProApp/TablePro/pull/4923))
- A Server Dashboard tile could keep showing its saved query's old result for a whole interval after the query was edited. ([#4929](https://github.com/TableProApp/TablePro/pull/4929))
- Join query builder checked or selected the wrong table's column when two picked tables shared a column name. ([#4931](https://github.com/TableProApp/TablePro/pull/4931))
- A materialized view or view opened from a tablepro:// link opened as a plain table. ([#4931](https://github.com/TableProApp/TablePro/pull/4931))
- Page Up and Page Down did nothing in the data grid and in lists. ([#4936](https://github.com/TableProApp/TablePro/pull/4936))
- Add Row in the toolbar stayed dimmed after a table loaded until the pointer moved. ([#4942](https://github.com/TableProApp/TablePro/pull/4942))
- The Open Quickly tip pointed to the File menu instead of the Navigate menu. ([#4942](https://github.com/TableProApp/TablePro/pull/4942))
- After a save, Edit offered an Undo that did nothing. ([#4943](https://github.com/TableProApp/TablePro/pull/4943))
- A new row could land under the bar that counts unsaved changes. ([#4943](https://github.com/TableProApp/TablePro/pull/4943))
- The sidebar's table count could stay the same after a table was created or imported. ([#4943](https://github.com/TableProApp/TablePro/pull/4943))
- In Create Table the grid moved as the list of missing details changed, and a header click reordered the columns. ([#4943](https://github.com/TableProApp/TablePro/pull/4943))
- Set Value while editing a cell saved the typed text first as its own undo step, or did nothing if the column refused it. ([#4944](https://github.com/TableProApp/TablePro/pull/4944))
- On iPhone and iPad, clearing a ClickHouse IPv4 or IPv6 field saved an empty string instead of NULL. ([#4944](https://github.com/TableProApp/TablePro/pull/4944))
- On iPhone and iPad, typing NULL in a typed field saved the text NULL, and clearing a PostgreSQL enum field failed. ([#4944](https://github.com/TableProApp/TablePro/pull/4944))
- Replace All counted replacements in cells the column refused to take. ([#4944](https://github.com/TableProApp/TablePro/pull/4944))
- Typing NULL in a number, date or other typed cell stored the text NULL instead of SQL NULL. ([#4944](https://github.com/TableProApp/TablePro/pull/4944))
- Switching a tunnel command's method kept the old method's command in the saved and exported connection. ([#4945](https://github.com/TableProApp/TablePro/pull/4945))
- A tunnel command that timed out lost the output it printed, so the error gave no reason. ([#4945](https://github.com/TableProApp/TablePro/pull/4945))
- Editing a Team Library connection let you pick a proxy or startup SQL that Save then dropped without a word. ([#4945](https://github.com/TableProApp/TablePro/pull/4945))
- The Import Commands alert showed a tunnel command for a different host than the one the connection opens. ([#4945](https://github.com/TableProApp/TablePro/pull/4945))
- A refused sign-in in the connection window offered Try Again and Show Connections but no way to edit the connection. ([#4946](https://github.com/TableProApp/TablePro/pull/4946))
- Tab titles dimmed when a sheet or panel took focus from the window. ([#4948](https://github.com/TableProApp/TablePro/pull/4948))


## [0.90.0](https://github.com/TableProApp/TablePro/releases/tag/v0.90.0) - 2026-12-07

Large query results take much less memory, and results you are not viewing move to disk past a set budget and come back without a re-run.
Opening and switching table tabs is faster, and a window with many tabs stays responsive.
The connections rail lists each connection once with its open databases under it, and a + button under it opens another connection.
Connection windows no longer join window tabs.

### Added

- The Raw SQL filter field closes brackets and quotes as you type. ([#4871](https://github.com/TableProApp/TablePro/pull/4871))
- A + button under the connections rail opens another connection. ([#4896](https://github.com/TableProApp/TablePro/pull/4896))
- View > Focus > Focus Connections (Control-Option-Command-0) moves focus to the connections rail. ([#4896](https://github.com/TableProApp/TablePro/pull/4896))

### Changed

- A change in one tab no longer refreshes every other tab in the window, so a window with many tabs stays responsive. ([#4865](https://github.com/TableProApp/TablePro/pull/4865))
- The PostgreSQL Server Dashboard refreshes in fewer queries and keeps a pending Commit or Rollback confirmation valid. ([#4868](https://github.com/TableProApp/TablePro/pull/4868))
- Tab in a filter field accepts the first completion when none is highlighted. ([#4871](https://github.com/TableProApp/TablePro/pull/4871))
- Switching between table tabs no longer rebuilds the table view each time, so a window with many tabs stays responsive. ([#4873](https://github.com/TableProApp/TablePro/pull/4873))
- Large query results take much less memory in the grid. ([#4877](https://github.com/TableProApp/TablePro/pull/4877))
- Find keeps up while you type in a large document, and showing many matches no longer slows scrolling. ([#4879](https://github.com/TableProApp/TablePro/pull/4879))
- Query results you are not viewing now use less memory, moved to disk and read back with no re-run. ([#4881](https://github.com/TableProApp/TablePro/pull/4881))
- Copying a large row selection no longer blocks the window or stops at 50,000 rows. ([#4882](https://github.com/TableProApp/TablePro/pull/4882))
- Opening and switching table tabs is faster, since the tab no longer rebuilds around the grid on each update. ([#4888](https://github.com/TableProApp/TablePro/pull/4888))
- Opening a PostgreSQL, MySQL, SQLite, SQL Server or DuckDB table takes less memory to load its rows. ([#4890](https://github.com/TableProApp/TablePro/pull/4890))
- Connection windows no longer join window tabs. ([#4894](https://github.com/TableProApp/TablePro/pull/4894))
- A hidden connections strip no longer reappears on its own when a connection goes down. ([#4895](https://github.com/TableProApp/TablePro/pull/4895))
- The connections rail lists each connection once, with its open databases under it, and shows tiles only when narrow. ([#4896](https://github.com/TableProApp/TablePro/pull/4896))

### Fixed

- Create Team Keys failed with "This Mac can't do that right now" for a team made on the web a moment before. ([#4853](https://github.com/TableProApp/TablePro/pull/4853))
- Undo of a pasted connection URL brought back a password that no longer applied after sync moved the connection. ([#4856](https://github.com/TableProApp/TablePro/pull/4856))
- Pasting a connection URL skipped a password field that sync had cleared, so the password had to be typed again. ([#4856](https://github.com/TableProApp/TablePro/pull/4856))
- TablePro Sync said it could not be reached while the server only asked this Mac to wait. ([#4857](https://github.com/TableProApp/TablePro/pull/4857))
- A Mac waiting for its approval ran into TablePro Sync's request limit, which held its sync for a minute. ([#4857](https://github.com/TableProApp/TablePro/pull/4857))
- A password you cleared on a connection another device had moved came back once you pointed the connection back. ([#4859](https://github.com/TableProApp/TablePro/pull/4859))
- Moving to or from iCloud gave the wrong reason when iCloud asked this Mac to wait, was not ready or had no space left. ([#4862](https://github.com/TableProApp/TablePro/pull/4862))
- Undo and redo did nothing in the Filters bar text fields. ([#4871](https://github.com/TableProApp/TablePro/pull/4871))
- The first Run on a restored query tab with saved parameter values reopened the parameter panel instead of running. ([#4878](https://github.com/TableProApp/TablePro/pull/4878))

### Security

- Approval prompts for a synced or team connection showed a password or token typed into its URL or host. ([#4854](https://github.com/TableProApp/TablePro/pull/4854))
- The Team Library conflict sheet showed a password or token typed into a URL, host or driver field. ([#4860](https://github.com/TableProApp/TablePro/pull/4860))
- An AWS SSM target starting with file:// made the AWS CLI read that file and send its contents to AWS. ([#4945](https://github.com/TableProApp/TablePro/pull/4945))
- An AWS SSM target or secret ID starting with http:// made AWS CLI version 1 fetch that URL and send what it got to AWS. ([#4953](https://github.com/TableProApp/TablePro/pull/4953))
- An AWS Secrets Manager secret ID starting with file:// made the AWS CLI read that file and send its contents to AWS. ([#4953](https://github.com/TableProApp/TablePro/pull/4953))


## [0.89.0](https://github.com/TableProApp/TablePro/releases/tag/v0.89.0) - 2026-12-04

TablePro Sync syncs your connections, passwords, settings and query history through your TablePro account, end-to-end encrypted.
Approve a new device when it shows the same five words, and move your data between iCloud and TablePro Sync in Settings > Sync.
Team Library connections carry their passwords, encrypted for the team, and team editors publish and edit them.
The connection editor is a window with a sidebar of sections, Settings is a macOS sidebar, and projects keep one product's connections apart.
Plugin updates arrive with the app update in one relaunch, and connecting, paging large tables and SQL exports are faster.
Organizations can sign in to their own TablePro server, and an older license key unlocks features only once exchanged for an account.

### Added

- Projects keep one product's connections apart: the list, search, Recent, saved queries and history follow it. ([#4376](https://github.com/TableProApp/TablePro/pull/4376))
- A connection can carry an Environment label, shown on its Welcome row and in the connection switcher. ([#4391](https://github.com/TableProApp/TablePro/pull/4391))
- The editor completes SurrealDB statements once connected. ([#4399](https://github.com/TableProApp/TablePro/pull/4399))
- Settings > Account has Devices, Teams, and Offline File and License Key pages, and Sign Out… asks first. ([#4413](https://github.com/TableProApp/TablePro/pull/4413))
- Keyboard shortcut rows have a context menu with Record Shortcut, Remove Shortcut and Reset to Default. ([#4413](https://github.com/TableProApp/TablePro/pull/4413))
- Extensions installs several plugins at once with Install from File…, or by dropping them on the pane. ([#4413](https://github.com/TableProApp/TablePro/pull/4413))
- Manage Themes is its own page in Appearance, and Undo of a theme change still works after going Back. ([#4413](https://github.com/TableProApp/TablePro/pull/4413))
- Each AI provider opens as its own page, with Edit Connection… for its name, Base URL and API key. ([#4413](https://github.com/TableProApp/TablePro/pull/4413))
- SSH profiles can be duplicated, and SSH passwords, passphrases and TOTP secrets have Show toggles. ([#4413](https://github.com/TableProApp/TablePro/pull/4413))
- Picking a custom slash command that uses {{body}} puts it in the AI chat composer to finish before sending. ([#4413](https://github.com/TableProApp/TablePro/pull/4413))
- Custom slash commands have their own page in Settings > AI. ([#4413](https://github.com/TableProApp/TablePro/pull/4413))
- Settings pages keep Back and Forward history, and tablepro://settings links can open a page inside a pane. ([#4413](https://github.com/TableProApp/TablePro/pull/4413))
- Settings > MCP has Tokens and Approved Connections pages. ([#4413](https://github.com/TableProApp/TablePro/pull/4413))
- General has Software Update and Command Line Tool pages, and the Software Update row shows a pending update. ([#4413](https://github.com/TableProApp/TablePro/pull/4413))
- A new connection set to the Production environment starts with Safe Mode at Alert. ([#4417](https://github.com/TableProApp/TablePro/pull/4417))
- Copy a connection as a URL, without its passwords, from the connection editor. ([#4417](https://github.com/TableProApp/TablePro/pull/4417))
- Paste a connection URL into Host to fill the connection editor. ([#4417](https://github.com/TableProApp/TablePro/pull/4417))
- Test Connection shows the server version and time, and names the step that failed. ([#4417](https://github.com/TableProApp/TablePro/pull/4417))
- Closing or quitting with unsaved connection edits asks whether to save them. ([#4417](https://github.com/TableProApp/TablePro/pull/4417))
- Option-click on a close button asks one Review Changes question for every window with unsaved changes. ([#4431](https://github.com/TableProApp/TablePro/pull/4431))
- SQLite CHECK value lists now also show in completion, Generate Rows and the MCP describe_table tool. ([#4458](https://github.com/TableProApp/TablePro/pull/4458))
- Each filter row has a play button, and Option-Command-Return, to apply only that row without changing any checkbox. ([#4460](https://github.com/TableProApp/TablePro/pull/4460))
- Sign in to your organization's own TablePro server with Use a Company Server, or set it with a configuration profile. ([#4471](https://github.com/TableProApp/TablePro/pull/4471))
- Team editors publish connections and saved queries to the Team Library. ([#4472](https://github.com/TableProApp/TablePro/pull/4472))
- The filter column picker can list columns alphabetically, from Settings > Data > Filters or the filter bar's ⋯ menu. ([#4479](https://github.com/TableProApp/TablePro/pull/4479))
- Settings > Keyboard can switch to the shortcuts of the app you used before. ([#4482](https://github.com/TableProApp/TablePro/pull/4482))
- A setup guide on first launch imports your connections from another app, or opens the sample or a new connection. ([#4482](https://github.com/TableProApp/TablePro/pull/4482))
- Sign in to a TablePro account, or your organization's TablePro server, on iPhone and iPad. ([#4492](https://github.com/TableProApp/TablePro/pull/4492))
- On iPhone and iPad, an organization's MDM can set the account server and turn off iCloud sync or usage data. ([#4492](https://github.com/TableProApp/TablePro/pull/4492))
- Configuration profiles can turn off iCloud sync, usage data and the plugin registry, and set the sync provider. ([#4497](https://github.com/TableProApp/TablePro/pull/4497))
- TablePro Sync syncs your connection, SSH and credential profile passwords end-to-end encrypted, on by default. ([#4685](https://github.com/TableProApp/TablePro/pull/4685))
- Team Library changes that wait for your approval show in Settings > Sync, with Review to approve them. ([#4685](https://github.com/TableProApp/TablePro/pull/4685))
- Team Library connections carry their passwords, encrypted for the team, so teammates connect without typing them. ([#4685](https://github.com/TableProApp/TablePro/pull/4685))
- When you and a teammate change the same Team Library item, TablePro shows only the fields you both changed. ([#4685](https://github.com/TableProApp/TablePro/pull/4685))
- Each team's keys page lists its members and their devices, and lets an owner rotate the team key. ([#4685](https://github.com/TableProApp/TablePro/pull/4685))
- Settings > Account > End-to-End Encryption approves a new device when its five words match, and keeps a recovery key. ([#4685](https://github.com/TableProApp/TablePro/pull/4685))
- TablePro Sync end-to-end encrypts everything it syncs, so the server can't read your connections, settings or saved SQL. ([#4685](https://github.com/TableProApp/TablePro/pull/4685))
- File > Publish Saved Queries to Team publishes your saved queries from the menu bar. ([#4685](https://github.com/TableProApp/TablePro/pull/4685))
- Settings > Sync moves your data between iCloud and TablePro Sync, in either direction. ([#4685](https://github.com/TableProApp/TablePro/pull/4685))
- Owners, admins and editors can edit a Team Library connection and publish the change to the team. ([#4685](https://github.com/TableProApp/TablePro/pull/4685))
- Team Library connections show who last changed them, and when, in their tooltip and editor. ([#4685](https://github.com/TableProApp/TablePro/pull/4685))
- While offline, TablePro Sync shows Waiting to Retry and keeps the time of the last sync across relaunches. ([#4685](https://github.com/TableProApp/TablePro/pull/4685))
- TablePro Sync syncs your connections, settings and query history through your TablePro account. ([#4685](https://github.com/TableProApp/TablePro/pull/4685))
- ER diagram lines run from each foreign key's row to the referenced row, with a toolbar toggle back to table edges. ([#4715](https://github.com/TableProApp/TablePro/pull/4715))
- Hovering an ER diagram relationship highlights the columns it joins and names the constraint and its column pairs. ([#4715](https://github.com/TableProApp/TablePro/pull/4715))
- Another device asking for your account's keys shows a notification, or an alert while TablePro is in front. ([#4751](https://github.com/TableProApp/TablePro/pull/4751))
- A key reset warns when you're a team's only owner or admin and others there hold its key. ([#4755](https://github.com/TableProApp/TablePro/pull/4755))
- A MariaDB column checked against a list of strings gets a value picker in the grid. ([#4771](https://github.com/TableProApp/TablePro/pull/4771))
- Server Dashboard tiles come in Small, Medium, Large and Extra Large, and a table tile shows the rows that fit it. ([#4800](https://github.com/TableProApp/TablePro/pull/4800))
- The inspector and the connection switcher name the server a connection reached and its version, such as PostgreSQL 17.2. ([#4807](https://github.com/TableProApp/TablePro/pull/4807))
- The sidebar and Structure filters match a table's or column's comment as well as its name. ([#4836](https://github.com/TableProApp/TablePro/pull/4836))

### Changed

- Prompt for password in the connection editor is now a Save Password menu: In Keychain or Ask Every Time. ([#4391](https://github.com/TableProApp/TablePro/pull/4391))
- Compare & Sync is now a module in Settings > Extensions: it stays on for existing installs and starts off on new ones. ([#4404](https://github.com/TableProApp/TablePro/pull/4404))
- The Settings window can be minimized, and its size resets once to fit the new layout. ([#4413](https://github.com/TableProApp/TablePro/pull/4413))
- Show line numbers moved under Gutter in Editor settings, and SQL Formatting shows its preview first. ([#4413](https://github.com/TableProApp/TablePro/pull/4413))
- The long-running work threshold in Notifications can be changed while notifications are off. ([#4413](https://github.com/TableProApp/TablePro/pull/4413))
- Clear Saved Changes in Data Rewind works without a license. ([#4413](https://github.com/TableProApp/TablePro/pull/4413))
- Settings moved to a macOS sidebar layout, with General split into General, Sidebar & Tabs and Connections. ([#4413](https://github.com/TableProApp/TablePro/pull/4413))
- Reassigning a shortcut held by several actions names each one and clears them all in one step. ([#4413](https://github.com/TableProApp/TablePro/pull/4413))
- The device limit and offline file notices open the matching page in Settings > Account. ([#4413](https://github.com/TableProApp/TablePro/pull/4413))
- Revoke… for MCP tokens and Forget All… for approved connections ask before they act. ([#4413](https://github.com/TableProApp/TablePro/pull/4413))
- Settings > Data is regrouped, and Query result limit is one pop-up with a No limit choice. ([#4413](https://github.com/TableProApp/TablePro/pull/4413))
- Keyboard settings search sits in the toolbar, and Restore Defaults… asks before resetting every shortcut. ([#4413](https://github.com/TableProApp/TablePro/pull/4413))
- Lists in Settings have a native add and remove bar inside their border. ([#4413](https://github.com/TableProApp/TablePro/pull/4413))
- Linked Folders and Trusted Links moved to Settings > Connections, and Forget All… asks first. ([#4413](https://github.com/TableProApp/TablePro/pull/4413))
- Settings labels lost their trailing colons, and help moved from tooltips into subtitles. ([#4413](https://github.com/TableProApp/TablePro/pull/4413))
- The Default AI policy in Settings > AI and the connection form's AI Policy show while AI features are off. ([#4413](https://github.com/TableProApp/TablePro/pull/4413))
- Settings > Sync shows What Syncs on the same page, and you can change it while sync is off. ([#4413](https://github.com/TableProApp/TablePro/pull/4413))
- SSH Servers in Settings > Profiles is now SSH Profiles. ([#4413](https://github.com/TableProApp/TablePro/pull/4413))
- Uninstalling an extension moves it to the Trash. ([#4413](https://github.com/TableProApp/TablePro/pull/4413))
- TablePro ships separate downloads for Apple silicon and Intel Macs, and an update fetches only the one your Mac runs. ([#4414](https://github.com/TableProApp/TablePro/pull/4414))
- The Welcome window opens faster, and the tags you filter by show in a bar above the connection list. ([#4415](https://github.com/TableProApp/TablePro/pull/4415))
- The connection editor is a window with a sidebar of sections, and New Connection asks for the database type first. ([#4417](https://github.com/TableProApp/TablePro/pull/4417))
- Switching to or opening a table with hundreds of columns is more than twice as fast. ([#4426](https://github.com/TableProApp/TablePro/pull/4426))
- Scrolling a grid with hundreds of columns uses about a third less CPU. ([#4426](https://github.com/TableProApp/TablePro/pull/4426))
- TablePro opens faster, most of all when it runs in a language other than English. ([#4430](https://github.com/TableProApp/TablePro/pull/4430))
- Deleting a connection also deletes its agent sessions and their conversations. ([#4431](https://github.com/TableProApp/TablePro/pull/4431))
- Open Quickly no longer reloads the database and schema lists after you open a table or run a query. ([#4433](https://github.com/TableProApp/TablePro/pull/4433))
- Open Quickly updates its results while you type on catalogs with tens of thousands of tables. ([#4433](https://github.com/TableProApp/TablePro/pull/4433))
- The sidebar filter shows each key at once when the list redraws quickly, instead of waiting 150 ms after every key. ([#4433](https://github.com/TableProApp/TablePro/pull/4433))
- An XLSX export cuts a value over Excel's 32,767-character cell limit and warns how many it cut. ([#4434](https://github.com/TableProApp/TablePro/pull/4434))
- Exports of very wide rows, and ClickHouse exports, no longer hold the whole result in memory. ([#4434](https://github.com/TableProApp/TablePro/pull/4434))
- SQL exports run about ten times faster, and XLSX exports are about a tenth of their old size. ([#4434](https://github.com/TableProApp/TablePro/pull/4434))
- A COMMIT or ROLLBACK of data changes no longer rereads the sidebar; DDL inside the transaction still refreshes it. ([#4445](https://github.com/TableProApp/TablePro/pull/4445))
- Switching back to a database or schema you browsed recently shows its objects without reading them again. ([#4445](https://github.com/TableProApp/TablePro/pull/4445), [#4771](https://github.com/TableProApp/TablePro/pull/4771))
- A SELECT in a query tab no longer counts the whole table it reads from. ([#4458](https://github.com/TableProApp/TablePro/pull/4458))
- Opening a table and saving a change send fewer queries, and a table's keys no longer wait for its row estimate. ([#4458](https://github.com/TableProApp/TablePro/pull/4458))
- The first query on a PostgreSQL connection no longer waits for a savepoint check. ([#4458](https://github.com/TableProApp/TablePro/pull/4458))
- The filter bar shows whether its rows are applied, and Clear is now Turn Off. ([#4460](https://github.com/TableProApp/TablePro/pull/4460))
- Filter settings moved from the filter bar to Settings > Data > Filters. ([#4460](https://github.com/TableProApp/TablePro/pull/4460))
- DuckDB is updated to 2.0.1. ([#4461](https://github.com/TableProApp/TablePro/pull/4461))
- Restyling a long wrapped line no longer typesets it again. ([#4475](https://github.com/TableProApp/TablePro/pull/4475))
- The Server Dashboard redraws its panes once per refresh instead of several times. ([#4476](https://github.com/TableProApp/TablePro/pull/4476))
- AI model pickers list the models your provider offers, by name, and mark deprecated ones with their retirement date. ([#4477](https://github.com/TableProApp/TablePro/pull/4477))
- An import from another app opens the connection it created; a file import selects what it created. ([#4482](https://github.com/TableProApp/TablePro/pull/4482))
- A Mac held to a company server doesn't open tablepro.app shared links or refresh the AI model list. ([#4497](https://github.com/TableProApp/TablePro/pull/4497))
- Large PostgreSQL, MongoDB and ClickHouse results take less memory. ([#4563](https://github.com/TableProApp/TablePro/pull/4563))
- Large PostgreSQL results load with less CPU. ([#4566](https://github.com/TableProApp/TablePro/pull/4566))
- Typing in a large SQL script no longer pauses while the run buttons in the gutter update. ([#4571](https://github.com/TableProApp/TablePro/pull/4571))
- Connections to one database through the same SSH server now share one sign-in, and SSH connects open one channel. ([#4573](https://github.com/TableProApp/TablePro/pull/4573))
- Connecting opens fewer server connections, and the sidebar and switchers list their objects sooner. ([#4575](https://github.com/TableProApp/TablePro/pull/4575))
- Procedures, triggers, types and schemas appear in the sidebar sooner after connecting to PostgreSQL. ([#4576](https://github.com/TableProApp/TablePro/pull/4576))
- Connecting to PostgreSQL, Redis and ClickHouse takes fewer round trips, most noticeable over slow links and SSH tunnels. ([#4578](https://github.com/TableProApp/TablePro/pull/4578))
- An export starts reading rows at once, sizing its progress bar from table statistics instead of counting rows first. ([#4579](https://github.com/TableProApp/TablePro/pull/4579))
- MongoDB collections open and page faster, and hold less memory, because each document is read once. ([#4580](https://github.com/TableProApp/TablePro/pull/4580))
- Large ClickHouse and SQL Server results load faster. ([#4581](https://github.com/TableProApp/TablePro/pull/4581))
- Health checks ping less often while TablePro is in the background. ([#4582](https://github.com/TableProApp/TablePro/pull/4582))
- The completion popup opens at its final size and keeps its rows steady while you type. ([#4583](https://github.com/TableProApp/TablePro/pull/4583))
- The SQL editor's undo history now holds at most 32 MB per query tab, dropping the oldest steps first. ([#4584](https://github.com/TableProApp/TablePro/pull/4584))
- Typing in a large SQL script no longer parses or copies the whole document on the main thread. ([#4585](https://github.com/TableProApp/TablePro/pull/4585))
- Redis key browsing pages forward without rescanning the keyspace, and reaches keys past the first 10,000. ([#4586](https://github.com/TableProApp/TablePro/pull/4586))
- Switching back to a query tab keeps its colors and no longer parses the whole script again. ([#4588](https://github.com/TableProApp/TablePro/pull/4588))
- A SQL dump of many PostgreSQL tables reads their structure in two queries per schema instead of three per table. ([#4592](https://github.com/TableProApp/TablePro/pull/4592))
- Table name completion stays fast on catalogs with tens of thousands of tables. ([#4593](https://github.com/TableProApp/TablePro/pull/4593))
- A gzipped SQL export compresses as it writes and can be split, and a .sql.gz import reads without unpacking first. ([#4594](https://github.com/TableProApp/TablePro/pull/4594))
- Reading a large schema or running a long script no longer holds the main thread while TablePro prepares and maps it. ([#4595](https://github.com/TableProApp/TablePro/pull/4595))
- Typing in the sidebar filter on a large catalog spends less time searching names. ([#4596](https://github.com/TableProApp/TablePro/pull/4596))
- Idle windows do less work, and a SOCKS, Cloudflare, Cloud SQL or tunnel command connection no longer keeps App Nap off. ([#4597](https://github.com/TableProApp/TablePro/pull/4597))
- The completion popup opens sooner after each key and takes less time away from typing. ([#4601](https://github.com/TableProApp/TablePro/pull/4601))
- Imports into SQL Server send fewer queries, and Table Transfer no longer slows the app while it copies rows. ([#4602](https://github.com/TableProApp/TablePro/pull/4602))
- Tables on PostgreSQL, MySQL, MariaDB and SQLite leave large text, JSON and binary values on the server until needed. ([#4603](https://github.com/TableProApp/TablePro/pull/4603))
- Binary Value Limit in the connection editor is now Large Value Limit, and covers text and JSON too. ([#4603](https://github.com/TableProApp/TablePro/pull/4603))
- Next, Previous and Last page on a large table with a primary key load about as fast as the first page. ([#4604](https://github.com/TableProApp/TablePro/pull/4604))
- Two saved queries with one name in a connection keep both, with a number added to the newer one's name. ([#4611](https://github.com/TableProApp/TablePro/pull/4611))
- The Local only mark in the connection list is now a laptop symbol that names no sync service. ([#4723](https://github.com/TableProApp/TablePro/pull/4723))
- The license ask now comes after a week of use, in the pause after a query finishes. ([#4729](https://github.com/TableProApp/TablePro/pull/4729))
- The license ask now asks everyone to support TablePro, offers Sign In when signed out, and drops I Use It Personally. ([#4729](https://github.com/TableProApp/TablePro/pull/4729))
- Each macOS user signed in on one Mac now shows as a device of its own in Settings > Account > Devices. ([#4746](https://github.com/TableProApp/TablePro/pull/4746))
- The cell editor wraps values up to 256 KB and opens one over 64 KB with the caret at the start. ([#4771](https://github.com/TableProApp/TablePro/pull/4771))
- A SQLite CHECK list that includes NULL no longer limits the cell to a picker, since it admits any value. ([#4771](https://github.com/TableProApp/TablePro/pull/4771))
- A Mac signed in with a license key says so, and asks you to sign in with your account before it uses TablePro Sync. ([#4798](https://github.com/TableProApp/TablePro/pull/4798))
- The inspector's Engine row shows only a table's own storage engine or access method, such as InnoDB or heap. ([#4807](https://github.com/TableProApp/TablePro/pull/4807))

### Removed

- TablePro no longer keeps a table load timing history file, and removes the one older versions left. ([#4435](https://github.com/TableProApp/TablePro/pull/4435))
- A license key from an older version unlocks features only once it is exchanged for a TablePro account. ([#4471](https://github.com/TableProApp/TablePro/pull/4471))

### Fixed

- A group or tag this version could not read was lost the next time the list was saved. ([#4376](https://github.com/TableProApp/TablePro/pull/4376))
- Connection search missed a connection by its tag, user, engine or group, and by two words typed together. ([#4376](https://github.com/TableProApp/TablePro/pull/4376))
- A group deleted on another device left its connections pointing at a group that no longer exists. ([#4376](https://github.com/TableProApp/TablePro/pull/4376))
- Closing the connection editor during a connection test left the test's password in the Keychain. ([#4391](https://github.com/TableProApp/TablePro/pull/4391))
- The same connect timeout resolved to different values on macOS and iOS. ([#4391](https://github.com/TableProApp/TablePro/pull/4391))
- Editing a connection deleted on another device opened a blank form that only failed on Save. ([#4391](https://github.com/TableProApp/TablePro/pull/4391))
- Copied SQL Server connection URLs started with `sql server://` once the driver had loaded. ([#4399](https://github.com/TableProApp/TablePro/pull/4399))
- DuckDB: an empty binary value saved or imported into a BLOB column turned into NULL. ([#4400](https://github.com/TableProApp/TablePro/pull/4400))
- SQLite: a statement given fewer values than it has placeholders ran with NULL in the rest instead of failing. ([#4405](https://github.com/TableProApp/TablePro/pull/4405))
- SQLite: an empty binary value saved or imported into a BLOB column turned into NULL. ([#4405](https://github.com/TableProApp/TablePro/pull/4405))
- On iOS, a SQLite table's generated columns were missing from its structure. ([#4405](https://github.com/TableProApp/TablePro/pull/4405))
- On iOS, an Oracle connection waited 30 seconds to sign in, whatever connect timeout it had. ([#4407](https://github.com/TableProApp/TablePro/pull/4407))
- On iOS, an Oracle table's identity and virtual columns were offered as ordinary values in the new row form. ([#4407](https://github.com/TableProApp/TablePro/pull/4407))
- Clearing Query History or Data Rewind could fail without showing an error. ([#4413](https://github.com/TableProApp/TablePro/pull/4413))
- A custom slash command typed with text after its name went to the model as plain text. ([#4413](https://github.com/TableProApp/TablePro/pull/4413))
- Saving an SSH profile while the Keychain was locked deleted its stored password, passphrase or TOTP secret. ([#4413](https://github.com/TableProApp/TablePro/pull/4413))
- TablePro notifications stayed silent when Play sound for notifications was on in System Settings. ([#4413](https://github.com/TableProApp/TablePro/pull/4413))
- After a slash command filled the AI chat composer, typed text landed before the command. ([#4413](https://github.com/TableProApp/TablePro/pull/4413))
- Settings pop-ups were blank when a stored value, such as a page size or a removed font, was not on the list. ([#4413](https://github.com/TableProApp/TablePro/pull/4413))
- The query timeout field in the connection form read Global (0) instead of the time it inherits. ([#4413](https://github.com/TableProApp/TablePro/pull/4413))
- A connection's secrets could be deleted when its SSH or credential profile changed while the editor was open. ([#4417](https://github.com/TableProApp/TablePro/pull/4417))
- Save stayed disabled by a field that was not on screen. ([#4417](https://github.com/TableProApp/TablePro/pull/4417))
- Saving a connection reverted a rename, group move or Safe Mode change made elsewhere while the editor was open. ([#4417](https://github.com/TableProApp/TablePro/pull/4417))
- Port fields accepted 0, 99999 or a port with spaces. ([#4417](https://github.com/TableProApp/TablePro/pull/4417))
- The file panel froze the app while browsing the Documents folder. ([#4417](https://github.com/TableProApp/TablePro/pull/4417))
- Test Connection kept showing Connected after the host or password changed. ([#4417](https://github.com/TableProApp/TablePro/pull/4417))
- Stepping through rows with a large JSON value in the inspector took seconds per row. ([#4427](https://github.com/TableProApp/TablePro/pull/4427))
- The JSON result view counted rows past the 50,000 it shows. ([#4427](https://github.com/TableProApp/TablePro/pull/4427))
- JSON values over 500,000 characters showed unindented in the inspector, the JSON viewer and Pretty Print. ([#4427](https://github.com/TableProApp/TablePro/pull/4427))
- Accessibility apps read a wrong character count from the query editor when the text held emoji. ([#4428](https://github.com/TableProApp/TablePro/pull/4428))
- Opening a long script in a window's first editor took seconds and gigabytes of memory. ([#4428](https://github.com/TableProApp/TablePro/pull/4428))
- Typing, completion and running the statement at the caret got slower as a script grew. ([#4428](https://github.com/TableProApp/TablePro/pull/4428))
- Syncing a settings change from an older Mac reset options a newer build had set, such as Emacs key bindings. ([#4429](https://github.com/TableProApp/TablePro/pull/4429))
- Compare & Sync offered to create or drop a table whose counterpart in the other schema could not be read. ([#4429](https://github.com/TableProApp/TablePro/pull/4429))
- Compare & Sync Apply sent its own BEGIN and COMMIT into a transaction already open on DuckDB or PGlite. ([#4429](https://github.com/TableProApp/TablePro/pull/4429))
- View ER Diagram was missing from the Favorites menu for a table in a schema named default. ([#4429](https://github.com/TableProApp/TablePro/pull/4429))
- A jump host that asks for a code after the key (publickey,keyboard-interactive) could not sign in. ([#4429](https://github.com/TableProApp/TablePro/pull/4429))
- Compare & Sync listed tables, views and routines in two schemas as one-sided instead of pairing them. ([#4429](https://github.com/TableProApp/TablePro/pull/4429))
- Vim's . repeated an older change instead of the last one, such as dd, J, ~ or text typed in Insert mode. ([#4429](https://github.com/TableProApp/TablePro/pull/4429))
- Clear All in the query parameter panel cleared only the last parameter. ([#4429](https://github.com/TableProApp/TablePro/pull/4429))
- Hide Column and Show All Columns did nothing in the Structure tab. ([#4429](https://github.com/TableProApp/TablePro/pull/4429))
- Switching query tabs carried the previous tab's caret and scroll position into the new tab. ([#4429](https://github.com/TableProApp/TablePro/pull/4429))
- Closing a connection that was still connecting left its SSH tunnel open until quit. ([#4429](https://github.com/TableProApp/TablePro/pull/4429))
- A moved column snapped back in a query result that had a hidden column. ([#4429](https://github.com/TableProApp/TablePro/pull/4429))
- Typing in a value window popped out of the inspector could change a row in another tab or another record. ([#4429](https://github.com/TableProApp/TablePro/pull/4429))
- Vim commands like x, r, ~ and o added or removed auto-paired brackets and quotes. ([#4429](https://github.com/TableProApp/TablePro/pull/4429))
- Save and Save on close wrote a query result's edits but skipped the tab's unsaved .sql file. ([#4429](https://github.com/TableProApp/TablePro/pull/4429))
- Approved write tool calls from one AI chat reply could run at the same time and out of order. ([#4429](https://github.com/TableProApp/TablePro/pull/4429))
- Compare showed a timestamptz copied into a column without a time zone as changed after every sync. ([#4429](https://github.com/TableProApp/TablePro/pull/4429))
- Clicking a Redis database replaced the selected tab and its unsaved commands, staged edits or sort. ([#4429](https://github.com/TableProApp/TablePro/pull/4429))
- Long AI chat conversations with tool calls stopped sending after the transcript was trimmed. ([#4429](https://github.com/TableProApp/TablePro/pull/4429))
- An ER diagram of a schema named default refreshed and saved against the schema the sidebar moved to. ([#4429](https://github.com/TableProApp/TablePro/pull/4429))
- Transfer Tables wrote into the destination session's current schema, with no way to pick another. ([#4429](https://github.com/TableProApp/TablePro/pull/4429))
- Stop and keep what ran in Compare & Sync reported changes PostgreSQL had rolled back as applied. ([#4429](https://github.com/TableProApp/TablePro/pull/4429))
- Every closed connection window stayed in memory, about 47 MB each. ([#4431](https://github.com/TableProApp/TablePro/pull/4431))
- The window's close button closed it without asking about unsaved changes or running work. ([#4431](https://github.com/TableProApp/TablePro/pull/4431))
- Excel had to repair an XLSX export that held a value over 32,767 characters. ([#4434](https://github.com/TableProApp/TablePro/pull/4434))
- View state stayed behind for deleted connections and for every database file or link ever opened. ([#4435](https://github.com/TableProApp/TablePro/pull/4435))
- A plugin installed from the registry without a build for this Mac's processor failed to load instead of updating. ([#4446](https://github.com/TableProApp/TablePro/pull/4446))
- A capped PostgreSQL or SQLite query with parameters held its whole result in memory before cutting it to the limit. ([#4458](https://github.com/TableProApp/TablePro/pull/4458))
- The Query menu's page commands could replace a query tab's SQL with a generated table query. ([#4458](https://github.com/TableProApp/TablePro/pull/4458))
- A large table's estimated row total went blank after saving an edit. ([#4458](https://github.com/TableProApp/TablePro/pull/4458))
- Share Result and Fetch All quoted the whole table's row count for a query result filtered by a WHERE clause. ([#4458](https://github.com/TableProApp/TablePro/pull/4458))
- A SQLite CHECK constraint listing numbers offered a value picker with blank entries. ([#4458](https://github.com/TableProApp/TablePro/pull/4458))
- Remove All Filters left an empty filter bar with no way to add a row. ([#4460](https://github.com/TableProApp/TablePro/pull/4460))
- Filter presets forgot Match all or Match any. ([#4460](https://github.com/TableProApp/TablePro/pull/4460))
- Removing a filter row also ran unapplied edits in the other rows. ([#4460](https://github.com/TableProApp/TablePro/pull/4460))
- Hidden columns were missing from the filter column menu. ([#4460](https://github.com/TableProApp/TablePro/pull/4460))
- Reopening a table ran its saved filter rows instead of the filter it was showing. ([#4460](https://github.com/TableProApp/TablePro/pull/4460))
- Search All Rows stopped filtering on the next page, sort or refresh. ([#4460](https://github.com/TableProApp/TablePro/pull/4460))
- The filter bar and status bar said no filter was applied while one still ran. ([#4460](https://github.com/TableProApp/TablePro/pull/4460))
- Renaming or dropping a column in the Structure tab left filters on the old column. ([#4460](https://github.com/TableProApp/TablePro/pull/4460))
- Down and Return in a filter value could pick from a suggestion list that had already closed. ([#4460](https://github.com/TableProApp/TablePro/pull/4460))
- A quack:// link opened an empty local DuckDB database instead of the Quack server it named. ([#4461](https://github.com/TableProApp/TablePro/pull/4461))
- A query whose CTE or alias was named like a function, such as WITH query(n), was refused as a write or a file read. ([#4461](https://github.com/TableProApp/TablePro/pull/4461))
- ChatGPT could not use models newer than GPT-5.6. ([#4477](https://github.com/TableProApp/TablePro/pull/4477))
- Inline suggestions on Claude ran at the reasoning effort set for chat. ([#4477](https://github.com/TableProApp/TablePro/pull/4477))
- Reasoning set to Off on Claude 5 models still ran extended thinking at high effort. ([#4477](https://github.com/TableProApp/TablePro/pull/4477))
- Maximum output tokens on a Claude provider was ignored while reasoning was on. ([#4477](https://github.com/TableProApp/TablePro/pull/4477))
- Claude offered a Minimal reasoning level it does not have and left out Max. ([#4477](https://github.com/TableProApp/TablePro/pull/4477))
- OpenAI models offered reasoning levels the API rejects, such as Minimal on GPT-5.6 and Low on GPT-5.5 Pro. ([#4477](https://github.com/TableProApp/TablePro/pull/4477))
- Switching connection in a window left nothing with keyboard focus, so every key beeped until you clicked. ([#4478](https://github.com/TableProApp/TablePro/pull/4478))
- Returning to a tab with Find open moved the keyboard into the find field. ([#4478](https://github.com/TableProApp/TablePro/pull/4478))
- Closing the connection or database chooser with the toolbar hidden left nothing with keyboard focus. ([#4478](https://github.com/TableProApp/TablePro/pull/4478))
- With the sidebar hidden, typing in a newly opened connection could open tables you could not see. ([#4478](https://github.com/TableProApp/TablePro/pull/4478))
- The selected object in the sidebar drew grey when a connection opened, until you switched to another window and back. ([#4478](https://github.com/TableProApp/TablePro/pull/4478))
- Switching apps reset several tables picked in the sidebar to the table of the open tab. ([#4478](https://github.com/TableProApp/TablePro/pull/4478))
- A connection that was already up opened with the keyboard in the sidebar filter instead of the object list. ([#4478](https://github.com/TableProApp/TablePro/pull/4478))
- Back and Forward left the sidebar on the table the tab showed before. ([#4478](https://github.com/TableProApp/TablePro/pull/4478))
- Inserting or deleting a column in a data file moved its filters, hidden columns and Display As onto another column. ([#4479](https://github.com/TableProApp/TablePro/pull/4479))
- Reset All Settings left the Filters settings unchanged. ([#4479](https://github.com/TableProApp/TablePro/pull/4479))
- Undoing an edit in a data file reset the hidden columns chosen after it. ([#4479](https://github.com/TableProApp/TablePro/pull/4479))
- The Keychain warning before an import counted fewer prompts than macOS shows. ([#4482](https://github.com/TableProApp/TablePro/pull/4482))
- Settings > Keyboard refused Control shortcuts that macOS binds only together with the Globe key. ([#4482](https://github.com/TableProApp/TablePro/pull/4482))
- Going back in Import from Other App turned Include passwords on again. ([#4482](https://github.com/TableProApp/TablePro/pull/4482))
- Passwords the Keychain refused during an import were dropped without a message. ([#4482](https://github.com/TableProApp/TablePro/pull/4482))
- Import from Other App preselected an app with no connections over one that had some. ([#4482](https://github.com/TableProApp/TablePro/pull/4482))
- Import from Other App showed 0 connections for an app whose data it could not read. ([#4482](https://github.com/TableProApp/TablePro/pull/4482))
- Import from Other App hid an app that was removed but left its connections behind. ([#4482](https://github.com/TableProApp/TablePro/pull/4482))
- Importing from an app with several projects read only the first project. ([#4482](https://github.com/TableProApp/TablePro/pull/4482))
- Query completion offered an enum array or list column's labels as if they were its values by @mvanhorn. ([#4494](https://github.com/TableProApp/TablePro/pull/4494))
- DuckDB enum labels with a backslash or leading or trailing spaces were altered in the grid's value picker by @mvanhorn. ([#4494](https://github.com/TableProApp/TablePro/pull/4494))
- Copy as INSERT dropped an Oracle row whose only columns were an always identity and virtual columns by @mvanhorn. ([#4494](https://github.com/TableProApp/TablePro/pull/4494))
- On iPhone and iPad, Oracle and PostgreSQL GENERATED ALWAYS identity columns could be edited, and saving failed by @mvanhorn. ([#4494](https://github.com/TableProApp/TablePro/pull/4494))
- On iPhone and iPad, query completion offered no values for ClickHouse Enum8 and Enum16 columns by @mvanhorn. ([#4494](https://github.com/TableProApp/TablePro/pull/4494))
- The SQL import dialog cut off its edges and did not line up the Encoding and On error options. ([#4495](https://github.com/TableProApp/TablePro/pull/4495))
- Import, export and table transfer stacked their progress, results and file editor as sheets on top of their own sheet. ([#4495](https://github.com/TableProApp/TablePro/pull/4495))
- Save Report… after an import showed nothing when the report could not be written. ([#4495](https://github.com/TableProApp/TablePro/pull/4495))
- A long SQLite statement or a wait on a locked SQLite file slowed down other connections. ([#4565](https://github.com/TableProApp/TablePro/pull/4565))
- With several carets in the SQL editor, moving them could leave every caret after the first drawn in its old place. ([#4570](https://github.com/TableProApp/TablePro/pull/4570))
- A ClickHouse text value that started with a byte order mark lost it in the grid and in exports. ([#4581](https://github.com/TableProApp/TablePro/pull/4581))
- A connection took up to two minutes to come back after Wi-Fi or a VPN reconnected. ([#4582](https://github.com/TableProApp/TablePro/pull/4582))
- Oracle connections failed with OracleRedirectError when a RAC SCAN listener or shared server redirected them. ([#4610](https://github.com/TableProApp/TablePro/pull/4610), [#4785](https://github.com/TableProApp/TablePro/pull/4785))
- Oracle 11.2 table DDL failed, and SQL dumps lost checks, function-based and DESC indexes, and views over 4,000 bytes. ([#4634](https://github.com/TableProApp/TablePro/pull/4634))
- On Oracle 11.2 the sidebar never loaded, long statements and values hung the session, and CLOB columns failed to read. ([#4634](https://github.com/TableProApp/TablePro/pull/4634))
- In full screen, a theme with a window background covered the top of the sidebar with a dark or light block. ([#4635](https://github.com/TableProApp/TablePro/pull/4635))
- Selected text and rows were hard to see in built-in themes such as GitHub Dark. ([#4636](https://github.com/TableProApp/TablePro/pull/4636))
- Typing in the Tags field of the connection form crashed the app. ([#4660](https://github.com/TableProApp/TablePro/pull/4660))
- VoiceOver could not open a row's menu in the connection list, sidebar, History or the data grid. ([#4664](https://github.com/TableProApp/TablePro/pull/4664))
- New Folder in the Favorites sidebar did not start renaming the folder it made. ([#4690](https://github.com/TableProApp/TablePro/pull/4690))
- A Favorites sidebar reload, such as a sync adding a row, ended a rename in progress. ([#4691](https://github.com/TableProApp/TablePro/pull/4691))
- Signing in to Amazon Keyspaces with AWS IAM failed with "Internal Server Error". ([#4712](https://github.com/TableProApp/TablePro/pull/4712))
- The ER diagram suggested a foreign key name already taken by a key it does not draw. ([#4715](https://github.com/TableProApp/TablePro/pull/4715))
- A foreign key replaced under its own name in the ER diagram drew on top of the key it replaces. ([#4715](https://github.com/TableProApp/TablePro/pull/4715))
- In the ER diagram, a SQLite key spelled in another case than its table could not be deleted and vanished on edit. ([#4715](https://github.com/TableProApp/TablePro/pull/4715))
- VoiceOver read the ER diagram's counts as "1 relationships" and "1 columns". ([#4715](https://github.com/TableProApp/TablePro/pull/4715))
- Editing a table in the ER diagram drew its foreign key into another schema to a same-named table. ([#4715](https://github.com/TableProApp/TablePro/pull/4715))
- Renaming a referenced column in the ER diagram left its relationships on the old name until the save. ([#4715](https://github.com/TableProApp/TablePro/pull/4715))
- A composite foreign key in the ER diagram drew as one line per column, each with its own cardinality. ([#4715](https://github.com/TableProApp/TablePro/pull/4715))
- A customer whose account was past its device limit was asked to buy a license. ([#4729](https://github.com/TableProApp/TablePro/pull/4729))
- Stop pressed just before a statement started didn't stop it, on 15 engines including MySQL, PostgreSQL and Redis. ([#4758](https://github.com/TableProApp/TablePro/pull/4758), [#4759](https://github.com/TableProApp/TablePro/pull/4759), [#4760](https://github.com/TableProApp/TablePro/pull/4760), [#4761](https://github.com/TableProApp/TablePro/pull/4761), [#4762](https://github.com/TableProApp/TablePro/pull/4762), [#4766](https://github.com/TableProApp/TablePro/pull/4766))
- MySQL 8 check constraints showed escaped clauses, so renaming one that held a string failed. ([#4771](https://github.com/TableProApp/TablePro/pull/4771))
- A query tab restored with its Parameters panel open needed two presses of Run. ([#4771](https://github.com/TableProApp/TablePro/pull/4771))
- Checks of a MariaDB temporary table went missing when the session used ANSI_QUOTES. ([#4771](https://github.com/TableProApp/TablePro/pull/4771))
- On a layout that types QWERTY with Command held, shortcut labels named the wrong key. ([#4771](https://github.com/TableProApp/TablePro/pull/4771))
- Sorting a partial query result lost Fetch All when the sorted query did not run. ([#4771](https://github.com/TableProApp/TablePro/pull/4771))
- Editing a MariaDB column in Structure dropped its CHECK when the check held an emoji. ([#4771](https://github.com/TableProApp/TablePro/pull/4771))
- Up and Down in the cell editor left the cell from the middle of a wrapped value. ([#4771](https://github.com/TableProApp/TablePro/pull/4771))
- The read-only value viewer opened a long value scrolled to its end. ([#4771](https://github.com/TableProApp/TablePro/pull/4771))
- Shortcut labels and menu key equivalents kept the keyboard layout TablePro launched with. ([#4771](https://github.com/TableProApp/TablePro/pull/4771))
- Fetch All marked a result complete when the read stopped early. ([#4771](https://github.com/TableProApp/TablePro/pull/4771))
- A late Stop could abort the ROLLBACK that ended a Snowflake transaction, leaving its locks held. ([#4778](https://github.com/TableProApp/TablePro/pull/4778))
- A script's next statement still ran when Stop was pressed while it waited to start. ([#4778](https://github.com/TableProApp/TablePro/pull/4778))
- A late Stop on MySQL, MariaDB or PostgreSQL could leave a transaction open with its locks, or roll back its COMMIT. ([#4784](https://github.com/TableProApp/TablePro/pull/4784))
- Refresh Now, and the refresh after Terminate or Cancel Query, did nothing while a Server Dashboard refresh ran. ([#4800](https://github.com/TableProApp/TablePro/pull/4800))
- Text dragged from another app over a Server Dashboard tile lit it up as a drop target. ([#4800](https://github.com/TableProApp/TablePro/pull/4800))
- Changing the Server Dashboard's refresh interval during a refresh skipped the next one. ([#4800](https://github.com/TableProApp/TablePro/pull/4800))
- A Server Dashboard tile in one column offered Move Left and Move Right, which moved it up and down. ([#4800](https://github.com/TableProApp/TablePro/pull/4800))
- A Server Dashboard table tile drew past its edges when it showed a row count and a footer. ([#4800](https://github.com/TableProApp/TablePro/pull/4800))
- A Server Dashboard tile showed only the first line of a cell broken with CR, CRLF or a Unicode line separator. ([#4800](https://github.com/TableProApp/TablePro/pull/4800))
- A SQL Server table's Total size left out its nonclustered indexes. ([#4807](https://github.com/TableProApp/TablePro/pull/4807))
- Structure Compare between SQLite and libSQL, or PostgreSQL and CockroachDB, flagged every table's engine. ([#4807](https://github.com/TableProApp/TablePro/pull/4807))
- A Valkey server showed as Redis 7.2.4. ([#4807](https://github.com/TableProApp/TablePro/pull/4807))
- An Oracle or Dameng server's version was cut off mid-word. ([#4807](https://github.com/TableProApp/TablePro/pull/4807))
- Case-insensitive filters on OpenSearch matched case-sensitively. ([#4807](https://github.com/TableProApp/TablePro/pull/4807))
- Redshift, StarRocks and OceanBase showed the PostgreSQL or MySQL version they are compatible with. ([#4807](https://github.com/TableProApp/TablePro/pull/4807))
- A Pro account was told Team Library and Team Catalog need a paid plan, without naming the Team plan. ([#4822](https://github.com/TableProApp/TablePro/pull/4822))
- A SQLite, DuckDB or libSQL file connection showed localhost under its name instead of its file. ([#4833](https://github.com/TableProApp/TablePro/pull/4833))
- Rows pasted in Structure stayed hidden when the filter didn't match them. ([#4836](https://github.com/TableProApp/TablePro/pull/4836))
- The Structure filter missed names that differed only in accents or had a trailing space. ([#4836](https://github.com/TableProApp/TablePro/pull/4836))
- The sidebar showed No Results while Redis keys or Recent tables matched the filter. ([#4836](https://github.com/TableProApp/TablePro/pull/4836))
- A sidebar filter of only spaces ran a search instead of showing the full list. ([#4836](https://github.com/TableProApp/TablePro/pull/4836))
- CockroachDB Table Info could show a built-in function's description for a table with no comment. ([#4836](https://github.com/TableProApp/TablePro/pull/4836))
- Updating TablePro asked for a second relaunch to update installed plugins. ([#4837](https://github.com/TableProApp/TablePro/pull/4837))
- A libSQL, Turso or cloud connection showed localhost instead of the server or account it connects to. ([#4839](https://github.com/TableProApp/TablePro/pull/4839))

### Security

- An outside MCP server's token must be entered again when its address moves to another scheme, host or port. ([#4413](https://github.com/TableProApp/TablePro/pull/4413))
- A synced SSH or credential profile deletion could mark an externally edited connections file as trusted. ([#4429](https://github.com/TableProApp/TablePro/pull/4429))
- MCP explain_query with an actual plan committed its statement under Manual Commit. ([#4429](https://github.com/TableProApp/TablePro/pull/4429))
- The AI chat's destructive tool ran in the current database while its approval card named another one. ([#4429](https://github.com/TableProApp/TablePro/pull/4429))
- An AI or MCP call naming another database on SQLite ran in the current database instead of failing. ([#4429](https://github.com/TableProApp/TablePro/pull/4429))
- Publishing to the Team Catalog wrote tunnel commands and startup commands in plain text to the shared folder. ([#4429](https://github.com/TableProApp/TablePro/pull/4429))
- An AI or MCP approval made before a reconnect could run its statement on the new connection without asking again. ([#4440](https://github.com/TableProApp/TablePro/pull/4440))
- An AI or MCP approval made with no database selected could run after the connection switched to another database. ([#4440](https://github.com/TableProApp/TablePro/pull/4440))
- MCP run_maintenance with a schema and no table could vacuum, analyze or reindex every database instead of that schema. ([#4440](https://github.com/TableProApp/TablePro/pull/4440))
- An approved AI or MCP statement with no database could run where an earlier USE had moved the connection. ([#4440](https://github.com/TableProApp/TablePro/pull/4440))
- An approved AI or MCP statement could run in another PostgreSQL schema after a SET search_path in the same session. ([#4440](https://github.com/TableProApp/TablePro/pull/4440))
- An approved statement on a fixed-database connection could run on a session that replaced the approved one. ([#4440](https://github.com/TableProApp/TablePro/pull/4440))
- An AI or MCP statement given a schema on MySQL, MariaDB or SQLite ran in the current database and ignored the schema. ([#4440](https://github.com/TableProApp/TablePro/pull/4440))
- An approved AI or MCP statement could run in another database or schema if the connection switched after approval. ([#4440](https://github.com/TableProApp/TablePro/pull/4440))
- An accepted MCP approval could be replayed within five minutes to run its statement again. ([#4440](https://github.com/TableProApp/TablePro/pull/4440))
- MCP switch_database on Oracle and other fixed-database engines let later calls name a database they never reached. ([#4440](https://github.com/TableProApp/TablePro/pull/4440))
- On SQL Server, an AI or MCP statement given another schema ran in the default schema instead of the one approved. ([#4440](https://github.com/TableProApp/TablePro/pull/4440))
- On BigQuery, an AI or MCP approval could name the saved database while the statement ran in the connection's project. ([#4440](https://github.com/TableProApp/TablePro/pull/4440))
- On ClickHouse with no database set, an approved AI or MCP statement could run elsewhere after the default changed. ([#4440](https://github.com/TableProApp/TablePro/pull/4440))
- Sign-in accepted an answer from another account server than the one the Mac asked. ([#4481](https://github.com/TableProApp/TablePro/pull/4481))
- A Team Library or linked folder connection used this Mac's SSH keys, agent or local files without asking. ([#4683](https://github.com/TableProApp/TablePro/pull/4683), [#4728](https://github.com/TableProApp/TablePro/pull/4728))
- An entitlement that lasted longer than TablePro ever issues one still unlocked features. ([#4756](https://github.com/TableProApp/TablePro/pull/4756))


## [0.88.0](https://github.com/TableProApp/TablePro/releases/tag/v0.88.0) - 2026-11-24

Share a query, a saved query or a result as a link anyone can open in a browser, with sensitive columns masked first.
iPhone and iPad export tables, results, selected rows or a whole database, and import CSV, JSON, XLSX and SQL files.
The editor tab bar scrolls and drags like the macOS one, tabs move between windows, and a query tab can be renamed.
Wrap Text shows long values on several lines in the data grid, and Option-Return opens a cell's value editor.
PostgreSQL, MySQL, SSH tunnels and large results take fewer round trips and less memory, and Vim mode acts more like Vim.
The setting that wrapped editor tabs onto more rows is gone.

### Added

- Open a shared link in TablePro to get its SQL in a new query tab, without running it. ([#4253](https://github.com/TableProApp/TablePro/pull/4253))
- Share a query, a saved query or a result as a link anyone can open in a browser. ([#4253](https://github.com/TableProApp/TablePro/pull/4253))
- Share Result masks columns that look sensitive before upload, and lets you keep, mask or remove each column. ([#4253](https://github.com/TableProApp/TablePro/pull/4253))
- Select several rows on iPhone and iPad to export, copy or delete them. ([#4302](https://github.com/TableProApp/TablePro/pull/4302))
- Export tables, query results, selected rows or a whole database to a file on iPhone and iPad. ([#4302](https://github.com/TableProApp/TablePro/pull/4302))
- Import CSV, JSON and XLSX files into a table, and run SQL files, on iPhone and iPad. ([#4302](https://github.com/TableProApp/TablePro/pull/4302))
- Drag an editor tab onto another window of the same connection to move it there. ([#4323](https://github.com/TableProApp/TablePro/pull/4323))
- Name a query tab by double-clicking it or choosing Rename Tab, and the name stays after a restart. ([#4343](https://github.com/TableProApp/TablePro/pull/4343))
- Open a cell's value editor from its context menu, the Query menu, or Option-Return. ([#4374](https://github.com/TableProApp/TablePro/pull/4374))
- Double-click a PHP serialized value in a read-only result to open it in the viewer. ([#4377](https://github.com/TableProApp/TablePro/pull/4377))
- Wrap Text in the data grid shows long values on several lines, up to 10 lines a row. ([#4378](https://github.com/TableProApp/TablePro/pull/4378))

### Changed

- Typing in the query editor no longer redraws the tab strip and the rest of the window on every keystroke. ([#4286](https://github.com/TableProApp/TablePro/pull/4286))
- Restore Dump's database picker shows favorite databases and their menu, like the toolbar switcher. ([#4303](https://github.com/TableProApp/TablePro/pull/4303))
- The editor tab bar now scrolls, animates and drags like the macOS tab bar. ([#4323](https://github.com/TableProApp/TablePro/pull/4323))
- Fetch All on PostgreSQL uses less memory, and binary columns load much faster. ([#4328](https://github.com/TableProApp/TablePro/pull/4328))
- TLS connections to PostgreSQL 17 and later skip a round trip once the server is known. ([#4328](https://github.com/TableProApp/TablePro/pull/4328))
- PostgreSQL connections open faster and a table's columns load in one round trip. ([#4328](https://github.com/TableProApp/TablePro/pull/4328))
- Spanner, Cloudflare D1 and SurrealDB tables are counted only when you choose Count Exactly. ([#4330](https://github.com/TableProApp/TablePro/pull/4330))
- Row totals stay in place while you page through a table, until you refresh or change the filters. ([#4330](https://github.com/TableProApp/TablePro/pull/4330))
- Large ClickHouse results decode about 2.7 times faster. ([#4331](https://github.com/TableProApp/TablePro/pull/4331))
- Oracle results that stream in fetch 1,000 rows per round trip instead of 50. ([#4331](https://github.com/TableProApp/TablePro/pull/4331))
- libSQL queries stop at the row limit instead of downloading the whole result first. ([#4331](https://github.com/TableProApp/TablePro/pull/4331))
- Snowflake table columns and details load without a running warehouse. ([#4331](https://github.com/TableProApp/TablePro/pull/4331))
- SSH tunnels transfer large results many times faster over high-latency connections. ([#4331](https://github.com/TableProApp/TablePro/pull/4331))
- Redis key browsing loads a page in fewer round trips on databases with 10,000 keys or more. ([#4332](https://github.com/TableProApp/TablePro/pull/4332))
- Elasticsearch deep pages no longer download the documents they skip. ([#4332](https://github.com/TableProApp/TablePro/pull/4332))
- MongoDB collection pages load without an extra round trip to the server. ([#4332](https://github.com/TableProApp/TablePro/pull/4332))
- Memcached key browsing reads a page of values in one request. ([#4332](https://github.com/TableProApp/TablePro/pull/4332))
- CSV and JSON exports of large tables finish several times faster. ([#4333](https://github.com/TableProApp/TablePro/pull/4333))
- Refreshing a database with thousands of tables now updates only the sidebar rows that changed. ([#4334](https://github.com/TableProApp/TablePro/pull/4334))
- Wide tables and long values draw and scroll faster in the data grid. ([#4335](https://github.com/TableProApp/TablePro/pull/4335))
- VoiceOver reads the data grid columns on screen, and scrolling sideways brings in the next ones. ([#4335](https://github.com/TableProApp/TablePro/pull/4335))
- Opening a table redraws the data grid once instead of several times. ([#4335](https://github.com/TableProApp/TablePro/pull/4335))
- Selecting hundreds of thousands of rows in the data grid stays responsive. ([#4335](https://github.com/TableProApp/TablePro/pull/4335))
- Typing on a long line with line wrapping off no longer lays out every visible line again. ([#4340](https://github.com/TableProApp/TablePro/pull/4340))
- Large results use less memory, and the first edit in one no longer pauses to copy every row. ([#4340](https://github.com/TableProApp/TablePro/pull/4340))
- Typing in a very large SQL file no longer pauses while syntax highlighting catches up. ([#4340](https://github.com/TableProApp/TablePro/pull/4340))
- MySQL and MariaDB no longer switch database before each statement, so paging and running queries take half the time. ([#4341](https://github.com/TableProApp/TablePro/pull/4341))
- Opening a MySQL or MariaDB table reads its columns in one round trip. ([#4341](https://github.com/TableProApp/TablePro/pull/4341))
- ROW_COUNT() and SHOW WARNINGS on MySQL and MariaDB answer for your last statement, not for a database switch. ([#4341](https://github.com/TableProApp/TablePro/pull/4341))
- A MySQL or MariaDB query with a row limit sends the limit together with the query. ([#4341](https://github.com/TableProApp/TablePro/pull/4341))
- PostgreSQL and SQL Server results take less CPU to read. ([#4342](https://github.com/TableProApp/TablePro/pull/4342))
- Table tabs open sorted by their primary key unless you chose another default row sort. ([#4344](https://github.com/TableProApp/TablePro/pull/4344))
- The first page of a Kafka topic loads with one request per broker instead of one per partition. ([#4349](https://github.com/TableProApp/TablePro/pull/4349))
- Cassandra table pages after the first load without preparing the query again. ([#4349](https://github.com/TableProApp/TablePro/pull/4349))
- The Data Dictionary export reads a PostgreSQL schema's columns, keys and indexes in one pass, not table by table. ([#4350](https://github.com/TableProApp/TablePro/pull/4350))
- BigQuery statements that finish within two seconds return in one request, without the half-second wait each one had. ([#4352](https://github.com/TableProApp/TablePro/pull/4352))
- DuckDB connections now refuse SET threads below the number of processors. ([#4354](https://github.com/TableProApp/TablePro/pull/4354))
- A PostgreSQL SQL export reads each schema's indexes, comments, sequences and enum types in one pass, not table by table. ([#4355](https://github.com/TableProApp/TablePro/pull/4355))
- A PostgreSQL SQL import stops at a statement read before an earlier write changed standard_conforming_strings. ([#4356](https://github.com/TableProApp/TablePro/pull/4356))
- A PostgreSQL SQL import with Wrap in transaction on sends its writes in batches, not one statement at a time. ([#4356](https://github.com/TableProApp/TablePro/pull/4356))
- Tables open a round trip sooner from the columns read with the schema, and a bar offers Reload if they changed since. ([#4357](https://github.com/TableProApp/TablePro/pull/4357))

### Removed

- Removed the setting that wrapped editor tabs onto more rows. ([#4323](https://github.com/TableProApp/TablePro/pull/4323))

### Fixed

- Switching tabs cleared the undo history of grid edits still waiting to be saved. ([#4283](https://github.com/TableProApp/TablePro/pull/4283))
- One connection TablePro could not read emptied the whole connection list and blocked saving. ([#4283](https://github.com/TableProApp/TablePro/pull/4283))
- After a reconnect lost a transaction, a grid save used up the warning meant for your next statement. ([#4283](https://github.com/TableProApp/TablePro/pull/4283))
- Choosing Save when closing a tab could save another tab instead if the selection changed while the prompt was up. ([#4286](https://github.com/TableProApp/TablePro/pull/4286))
- Query History saved the statements of a script without their schema, so reopening one ran in the default schema. ([#4286](https://github.com/TableProApp/TablePro/pull/4286))
- Importing a SQL file joined the words around a dropped comment, so `a/* x */FROM t` ran as `aFROM t`. ([#4289](https://github.com/TableProApp/TablePro/pull/4289))
- On iOS, a ROLLBACK after a MySQL `#` comment or a nested PostgreSQL comment left the transaction shown as open. ([#4289](https://github.com/TableProApp/TablePro/pull/4289))
- Importing a SQL file split a PostgreSQL `E'...'` string continued on the next line, or a SQLite `$name(...)` parameter. ([#4289](https://github.com/TableProApp/TablePro/pull/4289))
- The editor flagged a bracket inside a `$$` body, a `[name]`, a MySQL `#` comment or PostgreSQL's `'C:\'` as unmatched. ([#4289](https://github.com/TableProApp/TablePro/pull/4289))
- Query Insights grouped statements without the engine's quoting and comment rules, such as PostgreSQL's `'C:\'`. ([#4289](https://github.com/TableProApp/TablePro/pull/4289))
- Renaming a SQL Server column failed, or renamed the wrong one, when a schema or table name held a dot or a bracket. ([#4294](https://github.com/TableProApp/TablePro/pull/4294))
- An XLSX file with one huge shared string could use up memory while it was previewed. ([#4302](https://github.com/TableProApp/TablePro/pull/4302))
- A small SQL file whose last characters were Latin-1 was read as UTF-8. ([#4302](https://github.com/TableProApp/TablePro/pull/4302))
- Inserting a row of only defaults on Oracle did nothing on iPhone and iPad. ([#4302](https://github.com/TableProApp/TablePro/pull/4302))
- Markdown export cut emoji and dropped accents in aligned columns. ([#4302](https://github.com/TableProApp/TablePro/pull/4302))
- Oracle triggers were left out of SQL exports, and Oracle drops failed to restore before 23ai. ([#4302](https://github.com/TableProApp/TablePro/pull/4302))
- SQL exports wrote wrong trigger or routine drops for Cassandra, Teradata, SQL Server aggregates and DuckDB macros. ([#4302](https://github.com/TableProApp/TablePro/pull/4302))
- XLSX export dropped leading and trailing spaces in text cells. ([#4302](https://github.com/TableProApp/TablePro/pull/4302))
- CSV, JSON and XLSX import was offered for MongoDB and then failed. ([#4302](https://github.com/TableProApp/TablePro/pull/4302))
- Stopping an XLSX or Markdown export after its last row still saved the file. ([#4302](https://github.com/TableProApp/TablePro/pull/4302))
- SQL exports with Drop wrote DROP ROUTINE, which no database accepts, and dropped PostgreSQL procedures as functions. ([#4302](https://github.com/TableProApp/TablePro/pull/4302))
- SQL exports from two windows at once could leave out sequences and mix up their warnings. ([#4302](https://github.com/TableProApp/TablePro/pull/4302))
- PostgreSQL booleans showed as t and f on iPhone and iPad. ([#4302](https://github.com/TableProApp/TablePro/pull/4302))
- A SQL export of query results failed with Read every table at one snapshot turned on. ([#4302](https://github.com/TableProApp/TablePro/pull/4302))
- SQLite SQL exports dropped NUL characters inside text. ([#4302](https://github.com/TableProApp/TablePro/pull/4302))
- Copy as SQL INSERT on iPhone and iPad quoted MySQL BIT values and listed generated columns. ([#4302](https://github.com/TableProApp/TablePro/pull/4302))
- A Claude, Gemini, OpenAI or xAI reply that ended with nothing in it showed an empty message instead of an error. ([#4317](https://github.com/TableProApp/TablePro/pull/4317))
- PostgreSQL pages of a large table with no sort order no longer skip rows. ([#4328](https://github.com/TableProApp/TablePro/pull/4328))
- Views and tables with no row estimate no longer run a full row count when you open them. ([#4330](https://github.com/TableProApp/TablePro/pull/4330))
- Paging through a table without a primary key no longer rereads its structure on every page. ([#4330](https://github.com/TableProApp/TablePro/pull/4330))
- Clicking another table no longer waits for the previous table's structure to finish loading. ([#4330](https://github.com/TableProApp/TablePro/pull/4330))
- Snowflake clustering keys no longer come from a table whose name differs only by case. ([#4331](https://github.com/TableProApp/TablePro/pull/4331))
- Parquet exports of large tables no longer take most of the memory on your Mac. ([#4333](https://github.com/TableProApp/TablePro/pull/4333))
- On iPhone and iPad, one connection, group or tag the app could not read emptied the library and blocked changes. ([#4339](https://github.com/TableProApp/TablePro/pull/4339))
- After a dropped MySQL connection, a read could rerun on the wrong database when USE was typed without a space. ([#4341](https://github.com/TableProApp/TablePro/pull/4341))
- A reopened tab could share its Query number with another open tab. ([#4343](https://github.com/TableProApp/TablePro/pull/4343))
- Opening a new tab crashed when another tab was titled Query 9223372036854775807. ([#4343](https://github.com/TableProApp/TablePro/pull/4343))
- Renaming a database or schema replaced the SQL in a query tab whose last run read a table there. ([#4343](https://github.com/TableProApp/TablePro/pull/4343))
- After renaming a table or schema, the tab and the window title showed different names. ([#4343](https://github.com/TableProApp/TablePro/pull/4343))
- Tabs such as ER Diagram kept their old language after you changed the app's language. ([#4343](https://github.com/TableProApp/TablePro/pull/4343))
- A tab saved with Save As showed its file name without the extension, unlike the same file opened later. ([#4343](https://github.com/TableProApp/TablePro/pull/4343))
- A saved or shared tab titled Query 2 was renumbered when moved to another connection or restored. ([#4343](https://github.com/TableProApp/TablePro/pull/4343))
- After a COMMIT, autocomplete offered no columns before FROM until it read them again. ([#4344](https://github.com/TableProApp/TablePro/pull/4344))
- A saved connection the app could not read was replaced by its iCloud copy, or stayed after being deleted elsewhere. ([#4345](https://github.com/TableProApp/TablePro/pull/4345))
- In Vim mode, `w` stopped on a symbol followed by a variation selector, such as ❤️. ([#4347](https://github.com/TableProApp/TablePro/pull/4347))
- In Vim mode, marks stayed where they were when lines were typed, pasted or undone above them. ([#4347](https://github.com/TableProApp/TablePro/pull/4347))
- In Vim mode, `"a2p` pasted register a once and then the last yank, and `2P` mixed up the copies. ([#4347](https://github.com/TableProApp/TablePro/pull/4347))
- In Vim mode, Escape or leaving the command line kept a pending `d` or `c`, so the next key could delete text. ([#4347](https://github.com/TableProApp/TablePro/pull/4347))
- In Vim mode, `ip` dropped the last character of the last paragraph. ([#4347](https://github.com/TableProApp/TablePro/pull/4347))
- In Vim mode, `cw`, `cj`, `dF` and `db` at the start of a line changed more text than Vim does. ([#4347](https://github.com/TableProApp/TablePro/pull/4347))
- In Vim mode, Enter, `+` and `-` did nothing in Normal mode. ([#4347](https://github.com/TableProApp/TablePro/pull/4347))
- In Vim mode, `d%`, `c%`, `dn`, `d}`, `d'a` and other motions after an operator only moved the cursor. ([#4347](https://github.com/TableProApp/TablePro/pull/4347))
- In Vim mode, `a` and `p` on an empty line put the text on the next line. ([#4347](https://github.com/TableProApp/TablePro/pull/4347))
- In Vim mode, the next motion after `viw` shrank the selection instead of extending it. ([#4347](https://github.com/TableProApp/TablePro/pull/4347))
- A PostgreSQL dump of a table using one enum type in two columns listed each label twice, so its CREATE TYPE failed. ([#4355](https://github.com/TableProApp/TablePro/pull/4355))
- A SQL export or Data Dictionary dropped or mixed up tables and schemas whose names differ only in Unicode form. ([#4359](https://github.com/TableProApp/TablePro/pull/4359))
- A DuckDB SET or table function that calls nextval() no longer breaks the connection until it is reopened. ([#4364](https://github.com/TableProApp/TablePro/pull/4364))
- A SQL export dropped values or mixed up keys when two tables, columns or keys had names differing only in Unicode form. ([#4365](https://github.com/TableProApp/TablePro/pull/4365))
- The ER diagram, sidebar, autocomplete and compare merged tables or schemas named alike in two Unicode forms. ([#4366](https://github.com/TableProApp/TablePro/pull/4366))
- Pressing Return or typing on a checkbox cell opened a text field over the checkbox. ([#4374](https://github.com/TableProApp/TablePro/pull/4374))
- A Windows path or other text that only starts like a PHP token was shown as an invalid PHP value. ([#4377](https://github.com/TableProApp/TablePro/pull/4377))
- Remote libSQL and Turso queries lost binary values on reads or failed to send them as parameters by @shuvroroy. ([#4379](https://github.com/TableProApp/TablePro/pull/4379))
- Cross-engine Table Transfer and Data Sync wrote booleans, dates and arrays the target engine stored wrong. ([#4381](https://github.com/TableProApp/TablePro/pull/4381))
- SQL export wrote binary values Redshift and KingbaseES restored as the wrong bytes. ([#4381](https://github.com/TableProApp/TablePro/pull/4381))
- A sqlite:// or duckdb:// link read its parameters, such as name, as part of the file path. ([#4390](https://github.com/TableProApp/TablePro/pull/4390))
- Exporting tables from a SQLite file suggested the database file's full path as the file name. ([#4390](https://github.com/TableProApp/TablePro/pull/4390))
- A query edited past 2,000,000 characters kept stale syntax colors instead of turning plain text. ([#4392](https://github.com/TableProApp/TablePro/pull/4392))
- Read-Only Safe Mode blocked reading rows from BigQuery, Spanner, Elasticsearch, Typesense and etcd. ([#4397](https://github.com/TableProApp/TablePro/pull/4397))

### Security

- Opening or browsing a DuckDB file with deeply nested constraints, defaults or views could crash the app. ([#4293](https://github.com/TableProApp/TablePro/pull/4293))
- Attaching a DuckDB file with deeply nested constraints, defaults or views could crash the app. ([#4354](https://github.com/TableProApp/TablePro/pull/4354))


## [0.87.0](https://github.com/TableProApp/TablePro/releases/tag/v0.87.0) - 2026-11-17

Read-Only and Safe Mode hold on more engines, and the AI assistant and MCP clients see only what a connection allows. A Local only connection keeps its passwords off iCloud Keychain.
The tablepro command line was rebuilt, and 21 AI clients can be set up in one click from Connect a Client.
Table Health exports its findings, remembers resolved ones and runs more checks.
Query tabs keep earlier versions of their text under File > Revert To, and Manual Commit holds a connection's changes until you commit.
The grid colors values by type, and large results, queries and startup use less time and memory on macOS and iOS.

### Added

- PostgreSQL notices such as RAISE NOTICE show in the Output view, and a plan from EXPLAIN ANALYZE gains Output too. ([#4061](https://github.com/TableProApp/TablePro/pull/4061))
- Export Results… has a keyboard shortcut, ⌥⇧⌘E, which you can change in Settings > Keyboard. ([#4066](https://github.com/TableProApp/TablePro/pull/4066))
- The tablepro command lists databases, schemas and tables, describes and exports tables, and reports its status. ([#4145](https://github.com/TableProApp/TablePro/pull/4145))
- tablepro completion prints a completion script for zsh, bash and fish. ([#4145](https://github.com/TableProApp/TablePro/pull/4145))
- tablepro pair and tablepro unpair pair the command with TablePro or revoke its token. ([#4145](https://github.com/TableProApp/TablePro/pull/4145))
- The get_table_health MCP tool returns Table Health findings to a connected client. ([#4167](https://github.com/TableProApp/TablePro/pull/4167))
- Table Health exports findings to CSV, Excel, JSON and other formats, copies them, and saves every fix as one script. ([#4167](https://github.com/TableProApp/TablePro/pull/4167))
- Table Health marks new findings, keeps resolved ones and lets you ignore a finding, per database. ([#4167](https://github.com/TableProApp/TablePro/pull/4167))
- Table Health checks redundant and invalid indexes, values near their limit, transaction ID age and stale statistics. ([#4167](https://github.com/TableProApp/TablePro/pull/4167))
- Table Health finds reclaimable space on MySQL and MariaDB. ([#4167](https://github.com/TableProApp/TablePro/pull/4167))
- AWS IAM connections to Amazon RDS accept a custom CNAME as Host and follow it to the RDS endpoint on every connect. ([#4183](https://github.com/TableProApp/TablePro/pull/4183))
- Redshift AWS IAM sign-in accepts a custom domain name as Host. ([#4183](https://github.com/TableProApp/TablePro/pull/4183))
- Meta (Muse Spark, Muse Wonder, Muse Ember) is an AI provider in Add Provider, with its Base URL filled in. ([#4191](https://github.com/TableProApp/TablePro/pull/4191))
- PostgreSQL connections set to Verify Identity check the server against this Mac's trusted roots without a CA file. ([#4200](https://github.com/TableProApp/TablePro/pull/4200))
- Color values by type in Settings > Data colors strings, numbers, dates, binary, JSON, UUID and enum values. ([#4205](https://github.com/TableProApp/TablePro/pull/4205))
- A Values section in the Theme Editor sets the NULL, boolean and per-type value colors. ([#4205](https://github.com/TableProApp/TablePro/pull/4205))
- Autocomplete offers join conditions from foreign keys right after the ON of a join. ([#4210](https://github.com/TableProApp/TablePro/pull/4210))
- Connect a Client lists 21 AI clients, including Codex and VS Code, sets most up in one click and says when one connects. ([#4211](https://github.com/TableProApp/TablePro/pull/4211))
- The MCP Activity Log shows and filters by the client that made each call. ([#4211](https://github.com/TableProApp/TablePro/pull/4211))
- Query tabs keep earlier versions of their text, listed under File > Revert To. ([#4214](https://github.com/TableProApp/TablePro/pull/4214))
- Manual Commit keeps a connection's changes in a transaction until you commit or roll back. ([#4214](https://github.com/TableProApp/TablePro/pull/4214))
- The sidebar lists MySQL and MariaDB events and PostgreSQL extensions, and opens their DDL. ([#4214](https://github.com/TableProApp/TablePro/pull/4214))
- The ER diagram's Add Foreign Key sheet builds keys over several columns. ([#4214](https://github.com/TableProApp/TablePro/pull/4214))
- A table tab can refresh itself on an interval, set from its status bar or Database > Auto Refresh. ([#4214](https://github.com/TableProApp/TablePro/pull/4214))
- Always Allow grants for assistant tools can be removed with Forget under AI Policy in the connection form. ([#4219](https://github.com/TableProApp/TablePro/pull/4219))
- Settings > Data > Results kept per run limits how many results with rows a run keeps. ([#4246](https://github.com/TableProApp/TablePro/pull/4246))
- SQL import and the query editor load the rows of a PostgreSQL COPY ... FROM STDIN, as psql sends them. ([#4255](https://github.com/TableProApp/TablePro/pull/4255))

### Changed

- On iOS, usage data goes to PostHog instead of TablePro's server, and only after you choose Share Usage Data. ([#4058](https://github.com/TableProApp/TablePro/pull/4058))
- tablepro opens files and links in the TablePro it ships in, and a hidden connection exits 2 like an unknown one. ([#4145](https://github.com/TableProApp/TablePro/pull/4145))
- SQL passed to tablepro query that starts with a dash now goes after --. ([#4145](https://github.com/TableProApp/TablePro/pull/4145))
- tablepro exits 2 for a target that is neither a URL nor a file; open a file named like a command with tablepro open. ([#4145](https://github.com/TableProApp/TablePro/pull/4145))
- With Reduce Transparency on, themes now color the sidebar and inspector on macOS 26 and later. ([#4153](https://github.com/TableProApp/TablePro/pull/4153))
- Table Health opens one tab per database and stays on it when the sidebar switches database. ([#4167](https://github.com/TableProApp/TablePro/pull/4167))
- Run All shows statements that return no rows as one result, and keeps the last 100 results that return rows. ([#4200](https://github.com/TableProApp/TablePro/pull/4200))
- On iPad, every window of a connection now shows Reconnecting or Lost at the same time. ([#4201](https://github.com/TableProApp/TablePro/pull/4201))
- Bundled palette themes like Dracula and Nord color each value type, and booleans and values reach 4.5:1 on every row. ([#4205](https://github.com/TableProApp/TablePro/pull/4205))
- Themes that set Values colors, copies of built-in themes included, sync only to Macs on this version or later. ([#4207](https://github.com/TableProApp/TablePro/pull/4207))
- Edited cells in Dracula and Nord use a lighter tint, so values stay readable on them. ([#4207](https://github.com/TableProApp/TablePro/pull/4207))
- PostgreSQL connections open with five fewer round trips, so the sidebar lists tables sooner after a connect. ([#4209](https://github.com/TableProApp/TablePro/pull/4209))
- Query tabs on Trino, Neo4j and similar drivers no longer read every table's columns up front. ([#4209](https://github.com/TableProApp/TablePro/pull/4209))
- AI provider and MCP client lists show each brand's logo instead of a generic symbol. ([#4211](https://github.com/TableProApp/TablePro/pull/4211))
- Queries start sooner: running one no longer rewrites the whole execution log first. ([#4212](https://github.com/TableProApp/TablePro/pull/4212))
- Copilot's schema context covers up to Max schema tables tables, the ones the current statement names first. ([#4218](https://github.com/TableProApp/TablePro/pull/4218))
- A connection on an SSH profile asks once more before it signs in with this Mac's credentials or environment variables. ([#4222](https://github.com/TableProApp/TablePro/pull/4222))
- Reset All Settings keeps AI providers, their API keys and the Enable AI Features switch. ([#4222](https://github.com/TableProApp/TablePro/pull/4222))
- On iOS, a PostgreSQL connection opens straight into the database and schema you last used. ([#4228](https://github.com/TableProApp/TablePro/pull/4228))
- The iOS app starts faster: it no longer rebuilds Spotlight entries, widgets and Shortcuts at every launch. ([#4228](https://github.com/TableProApp/TablePro/pull/4228))
- Returning to the iOS app syncs with iCloud at most once a minute. ([#4228](https://github.com/TableProApp/TablePro/pull/4228))
- Large iOS query results use less memory, so more rows fit before the app stops at its memory limit. ([#4228](https://github.com/TableProApp/TablePro/pull/4228))
- Opening a table on iOS shows its rows before the row count finishes, and sorting no longer counts the table again. ([#4228](https://github.com/TableProApp/TablePro/pull/4228))
- Switching back to TablePro syncs with iCloud at most once a minute. ([#4229](https://github.com/TableProApp/TablePro/pull/4229))
- Opening a remote database file over SFTP downloads it several times faster on high-latency links. ([#4229](https://github.com/TableProApp/TablePro/pull/4229))
- A theme edited in Finder or another app loads as soon as it is saved. ([#4229](https://github.com/TableProApp/TablePro/pull/4229))
- TablePro and its plugins are smaller to download and install. ([#4233](https://github.com/TableProApp/TablePro/pull/4233))
- MySQL, MariaDB, TiDB and OceanBase count an UPDATE's matched rows as affected, unchanged rows included. ([#4242](https://github.com/TableProApp/TablePro/pull/4242))
- Read-Only blocks a query that calls a function which may change data, and names the level that runs it. ([#4244](https://github.com/TableProApp/TablePro/pull/4244))
- An AI agent's statement over an open Teradata transaction is refused, since a failure would roll it all back. ([#4246](https://github.com/TableProApp/TablePro/pull/4246))
- A Teradata script that starts with BT runs as its own transaction instead of inside one TablePro opens. ([#4246](https://github.com/TableProApp/TablePro/pull/4246))
- Closing, disconnecting, quitting or relaunching with an open transaction now offers Commit as well as Roll Back. ([#4247](https://github.com/TableProApp/TablePro/pull/4247))
- On iOS, reopening a MySQL, MariaDB or TiDB connection on the database you last used takes fewer round trips. ([#4252](https://github.com/TableProApp/TablePro/pull/4252))
- iOS Read-Only runs PostgreSQL, MySQL and MariaDB queries in a read-only transaction, so the server refuses their writes. ([#4257](https://github.com/TableProApp/TablePro/pull/4257))
- Read-Only and Edit mode treat Redis module and new data-type reads, and Elasticsearch POST reads, as reads. ([#4260](https://github.com/TableProApp/TablePro/pull/4260))
- Deleting one document, row or key by its ID is a write, so AI Edit mode and MCP's execute_query can run it. ([#4262](https://github.com/TableProApp/TablePro/pull/4262))
- Read-Only runs Oracle MATCH_RECOGNIZE queries that use PREV, NEXT, FIRST, LAST, CLASSIFIER or MATCH_NUMBER. ([#4262](https://github.com/TableProApp/TablePro/pull/4262))
- The SQL import progress bar follows how much of the file has been read, so it moves while a large COPY block loads. ([#4263](https://github.com/TableProApp/TablePro/pull/4263))
- With iCloud sync on, changes from your other devices arrive within seconds while TablePro runs, in the background too. ([#4266](https://github.com/TableProApp/TablePro/pull/4266))
- On iOS, changes from your other devices arrive within seconds while the app is open or iOS wakes it. ([#4266](https://github.com/TableProApp/TablePro/pull/4266))

### Fixed

- Oracle output from a grid save, Commit or an AI statement showed under the next statement run from the editor. ([#4061](https://github.com/TableProApp/TablePro/pull/4061))
- A database or schema's Export… in the sidebar showed ⇧⌘E, which exports the selected tables instead. ([#4066](https://github.com/TableProApp/TablePro/pull/4066))
- The Restore Previous Values toolbar button ignored a shortcut assigned to it in Settings > Keyboard. ([#4066](https://github.com/TableProApp/TablePro/pull/4066))
- tablepro query with TablePro closed could start another copy of TablePro, or the iPad app, and then time out. ([#4145](https://github.com/TableProApp/TablePro/pull/4145))
- Revoking an MCP token showed it as revoked even when TablePro could not save the change. ([#4145](https://github.com/TableProApp/TablePro/pull/4145))
- Settings offered a tablepro link line that broke once TablePro left its disk image. ([#4145](https://github.com/TableProApp/TablePro/pull/4145))
- tablepro --help and tablepro --version opened TablePro instead of printing help or the version. ([#4145](https://github.com/TableProApp/TablePro/pull/4145))
- Bars in the inspector lost their background under a theme on macOS 13 to 15. ([#4153](https://github.com/TableProApp/TablePro/pull/4153))
- The license notice over Charts and Query Insights covered a themed window in system gray with Reduce Transparency on. ([#4153](https://github.com/TableProApp/TablePro/pull/4153))
- Filter bar rows no longer center or drift out of line when a value is a pop-up, Between or Raw SQL. ([#4164](https://github.com/TableProApp/TablePro/pull/4164))
- Table Health reported a PostgreSQL standby's activity counters and objects an extension owns. ([#4167](https://github.com/TableProApp/TablePro/pull/4167))
- Editing a Redis string value in the grid removed the key's TTL. ([#4174](https://github.com/TableProApp/TablePro/pull/4174))
- Editing a MySQL or MariaDB trigger dropped it and ran its body as a statement. ([#4174](https://github.com/TableProApp/TablePro/pull/4174))
- Copying a PostgreSQL text array into a JSON column wrote invalid JSON or turned strings into numbers. ([#4174](https://github.com/TableProApp/TablePro/pull/4174))
- Saving a connection deleted its API token, TOTP secret or key passphrase when the Keychain could not be read. ([#4174](https://github.com/TableProApp/TablePro/pull/4174))
- A SQL dump of a MySQL BIT column restored different values than the table held. ([#4174](https://github.com/TableProApp/TablePro/pull/4174))
- Choosing Save on a second closing tab while the first was still saving left the first tab unclosable. ([#4174](https://github.com/TableProApp/TablePro/pull/4174))
- Format Query put spaces around the @ of a MySQL account name or quoted user variable. ([#4174](https://github.com/TableProApp/TablePro/pull/4174))
- Editing a MySQL or MariaDB BIT cell saved the wrong value: 5 was stored as 53. ([#4174](https://github.com/TableProApp/TablePro/pull/4174))
- Running a query over an edited result discarded the unsaved edits without asking. ([#4174](https://github.com/TableProApp/TablePro/pull/4174))
- Adding an Elasticsearch row with an _id that exists replaced the existing document. ([#4174](https://github.com/TableProApp/TablePro/pull/4174))
- XLSX export turned text such as 1E5 or Infinity into numbers and lost digits of long ids. ([#4174](https://github.com/TableProApp/TablePro/pull/4174))
- A query approved in Safe Mode after switching tabs ran in the newly selected tab's database. ([#4174](https://github.com/TableProApp/TablePro/pull/4174))
- Pasting or bulk-editing tens of thousands of rows froze the window for many seconds. ([#4174](https://github.com/TableProApp/TablePro/pull/4174))
- Items deleted on another Mac while their sync category was off stayed here and could come back everywhere. ([#4174](https://github.com/TableProApp/TablePro/pull/4174))
- A DuckDB export or table copy of more than 5,000,000 rows stopped at 5,000,000 and reported success. ([#4174](https://github.com/TableProApp/TablePro/pull/4174))
- A Snowflake statement still running after 45 minutes was reported as failed but kept running on the server. ([#4174](https://github.com/TableProApp/TablePro/pull/4174))
- Rebuilding a SQLite table with a transaction open in the editor deleted its child rows. ([#4174](https://github.com/TableProApp/TablePro/pull/4174))
- Editing a field inside an Elasticsearch object left the old value in the document beside the new one. ([#4174](https://github.com/TableProApp/TablePro/pull/4174))
- Stopping the assistant during a tool call broke the conversation; every later message failed. ([#4174](https://github.com/TableProApp/TablePro/pull/4174))
- Deleting a row with unsaved edits could delete a different row, or none. ([#4174](https://github.com/TableProApp/TablePro/pull/4174))
- Keyword casing rewrote words inside string literals and in non-SQL editors such as MongoDB. ([#4174](https://github.com/TableProApp/TablePro/pull/4174))
- Parquet export wrote NULL for values that did not fit the column type, with no warning. ([#4174](https://github.com/TableProApp/TablePro/pull/4174))
- A structure save that failed part way on MySQL left edits staged that could not be saved again. ([#4174](https://github.com/TableProApp/TablePro/pull/4174))
- Copy DDL and SQL export recreated a PostgreSQL partitioned or unlogged table as a plain table. ([#4174](https://github.com/TableProApp/TablePro/pull/4174))
- An error sent mid-stream by an OpenAI-compatible or Gemini provider ended the reply silently. ([#4174](https://github.com/TableProApp/TablePro/pull/4174))
- Cmd+Return right after typing in a very large script ran the text from before the last keystrokes. ([#4174](https://github.com/TableProApp/TablePro/pull/4174))
- Parquet export wrote wrong bytes for binary values and NULL for an empty one. ([#4174](https://github.com/TableProApp/TablePro/pull/4174))
- Saving, switching tabs during the Safe Mode prompt, then approving wiped the other tab's edits. ([#4174](https://github.com/TableProApp/TablePro/pull/4174))
- A save could fail on a unique constraint because edits ran before earlier deletes. ([#4174](https://github.com/TableProApp/TablePro/pull/4174))
- Saving a password failed silently when the Keychain held both a synced and a local copy for the connection. ([#4174](https://github.com/TableProApp/TablePro/pull/4174))
- Kafka topics and SurrealDB tables were browsed with a generic SQL SELECT instead of the driver's own query. ([#4174](https://github.com/TableProApp/TablePro/pull/4174))
- A long Snowflake statement was run a second time when the session expired while it ran. ([#4174](https://github.com/TableProApp/TablePro/pull/4174))
- Exporting an empty PostgreSQL table to CSV with field names wrote no header line. ([#4174](https://github.com/TableProApp/TablePro/pull/4174))
- Reopening a closed connection from a deeplink or history replaced its saved tabs with one tab. ([#4174](https://github.com/TableProApp/TablePro/pull/4174))
- CSV import silently dropped extra fields. ([#4174](https://github.com/TableProApp/TablePro/pull/4174))
- Format Query split PostgreSQL operators such as pgvector's <#> or pg_trgm's <%. ([#4174](https://github.com/TableProApp/TablePro/pull/4174))
- Renaming an etcd key or adding one overwrote an existing key, and a rename took two separate steps. ([#4174](https://github.com/TableProApp/TablePro/pull/4174))
- A sidebar command on another database's table ran on the current database when the switch failed. ([#4174](https://github.com/TableProApp/TablePro/pull/4174))
- An outside MCP server with long or dotted tool names made every chat request on its connections fail. ([#4174](https://github.com/TableProApp/TablePro/pull/4174))
- Pasting spreadsheet rows whose first cell is empty shifted every value one column left. ([#4174](https://github.com/TableProApp/TablePro/pull/4174))
- After a dropped connection reconnected, statements ran outside the transaction that was lost, with no error. ([#4174](https://github.com/TableProApp/TablePro/pull/4174))
- Editing a MongoDB string field to text that looks like a number or boolean changed its type. ([#4174](https://github.com/TableProApp/TablePro/pull/4174))
- Shortcuts Add Rows inserted empty CSV cells as empty strings instead of NULL or the column default. ([#4174](https://github.com/TableProApp/TablePro/pull/4174))
- One unreadable saved MCP token, or a failed keychain read, removed every paired client's token. ([#4174](https://github.com/TableProApp/TablePro/pull/4174))
- Redoing a cell edit on a row with another unsaved edit showed the value but never saved it. ([#4174](https://github.com/TableProApp/TablePro/pull/4174))
- A transaction opened in a tab on another PostgreSQL database was silently rolled back after a few minutes. ([#4174](https://github.com/TableProApp/TablePro/pull/4174))
- Renaming a Redis key or adding a string key overwrote an existing key of that name. ([#4174](https://github.com/TableProApp/TablePro/pull/4174))
- A failed trigger edit could leave the trigger dropped with only a syntax error shown. ([#4174](https://github.com/TableProApp/TablePro/pull/4174))
- A DuckDB query over a very large result held every row in memory twice before showing the first page. ([#4174](https://github.com/TableProApp/TablePro/pull/4174))
- Edits left on a background tab were reapplied to a different result that arrived while it was hidden. ([#4174](https://github.com/TableProApp/TablePro/pull/4174))
- A write that outlasted the MCP or assistant timeout was reported as failed although it was applied. ([#4174](https://github.com/TableProApp/TablePro/pull/4174))
- Query parameters mistook Snowflake paths, array slices or ClickHouse typed slots for :name parameters. ([#4174](https://github.com/TableProApp/TablePro/pull/4174))
- Editing a string in an untyped SurrealDB field to text that looks like a number changed its type. ([#4174](https://github.com/TableProApp/TablePro/pull/4174))
- On macOS 27, clicking a row in a list or table no longer leaves its selection grey and the arrow keys going elsewhere. ([#4175](https://github.com/TableProApp/TablePro/pull/4175))
- Return and Delete on a selected row in the Welcome window, Favorites and the connections strip no longer do nothing. ([#4175](https://github.com/TableProApp/TablePro/pull/4175))
- The host, attached database and extension lists in the connection form no longer hide the rows that do not fit. ([#4175](https://github.com/TableProApp/TablePro/pull/4175))
- A password saved on iOS while Sync Passwords was off went unused once Sync Passwords was turned back on. ([#4177](https://github.com/TableProApp/TablePro/pull/4177))
- Stop on iOS left a MySQL statement running on the server, which then committed it. ([#4177](https://github.com/TableProApp/TablePro/pull/4177))
- Saving a password on iOS with Sync Passwords off deleted the iCloud Keychain copy your other devices use. ([#4177](https://github.com/TableProApp/TablePro/pull/4177))
- Switching apps on iOS with a DuckDB transaction open rolled it back without any message. ([#4177](https://github.com/TableProApp/TablePro/pull/4177))
- MySQL statements on iOS that ran past 30 seconds failed while the server kept running and committed them. ([#4177](https://github.com/TableProApp/TablePro/pull/4177))
- A PostgreSQL query on iOS hung for about two hours when the network dropped its reply. ([#4177](https://github.com/TableProApp/TablePro/pull/4177))
- Pasting spreadsheet rows with empty cells wrote NULL instead of the column's default value. ([#4178](https://github.com/TableProApp/TablePro/pull/4178))
- A structure save or column reorder that failed part way did not say which changes were already applied. ([#4178](https://github.com/TableProApp/TablePro/pull/4178))
- Claude Agent asked for MCP access to the chat's connection on every message at Ask Once. ([#4178](https://github.com/TableProApp/TablePro/pull/4178))
- Reading a SQLite full-text search table over MCP or from the assistant failed with authorization denied. ([#4178](https://github.com/TableProApp/TablePro/pull/4178))
- Saving, closing or switching tabs right after typing in a very large script lost the last keystrokes. ([#4178](https://github.com/TableProApp/TablePro/pull/4178))
- A password saved while Sync Passwords was off went unused once Sync Passwords was turned back on. ([#4178](https://github.com/TableProApp/TablePro/pull/4178))
- A MySQL or MariaDB query with no query timeout hung for about two hours when the network dropped its reply. ([#4178](https://github.com/TableProApp/TablePro/pull/4178))
- Saving a connection rewrote passwords you did not change, overwriting a newer one saved on another device. ([#4178](https://github.com/TableProApp/TablePro/pull/4178))
- Editing a SurrealDB field that held both strings and numbers changed the edited value's type. ([#4178](https://github.com/TableProApp/TablePro/pull/4178))
- Adding a Redis hash, list, set or sorted set key in the grid wrote into an existing key of that name. ([#4178](https://github.com/TableProApp/TablePro/pull/4178))
- Items deleted on another Mac came back after iCloud sync had to download everything again. ([#4178](https://github.com/TableProApp/TablePro/pull/4178))
- Switching databases on a connection that reconnects to switch rolled back an open transaction without asking. ([#4178](https://github.com/TableProApp/TablePro/pull/4178))
- Importing, copying or syncing rows into a MySQL or MariaDB BIT column stored the wrong value: 5 became 53. ([#4178](https://github.com/TableProApp/TablePro/pull/4178))
- Text over 4 KB in a SQL Server, Oracle or DuckDB table on iOS could not be loaded in full, edited or copied. ([#4179](https://github.com/TableProApp/TablePro/pull/4179))
- A large MySQL or SQL Server query on iOS kept downloading every remaining row after the row cap was reached. ([#4179](https://github.com/TableProApp/TablePro/pull/4179))
- The query timeout on iOS was ignored on PostgreSQL, Redshift and Oracle, and as a lock timeout on SQL Server. ([#4179](https://github.com/TableProApp/TablePro/pull/4179))
- After a low-memory trim on iOS, the data browser's page range named rows it no longer showed. ([#4179](https://github.com/TableProApp/TablePro/pull/4179))
- A MySQL result on iOS that exactly filled the row cap said more rows were left out. ([#4179](https://github.com/TableProApp/TablePro/pull/4179))
- Run All on a script with thousands of statements froze the window and its result chooser. ([#4181](https://github.com/TableProApp/TablePro/pull/4181))
- XLSX export held the whole workbook in memory several times and hit the 4 GB limit only after reading every row. ([#4181](https://github.com/TableProApp/TablePro/pull/4181))
- Typing in the row inspector after Fetch All on a large result lagged on every key. ([#4181](https://github.com/TableProApp/TablePro/pull/4181))
- Stopping an export from SAP HANA, Teradata, InfluxDB, Cloudflare R2 SQL or Memcached left its query running. ([#4181](https://github.com/TableProApp/TablePro/pull/4181))
- Filling a column, pasting over many rows or undoing it in a large result hung the app. ([#4181](https://github.com/TableProApp/TablePro/pull/4181))
- AI chat could read foreign keys for every table in a large schema on Snowflake, Trino, ClickHouse and others. ([#4181](https://github.com/TableProApp/TablePro/pull/4181))
- A capped PostgreSQL query or a cancelled export inside a transaction read the whole result. ([#4181](https://github.com/TableProApp/TablePro/pull/4181))
- The app froze during the first iCloud sync of a large connection library. ([#4181](https://github.com/TableProApp/TablePro/pull/4181))
- Refreshing many databases or schemas at once could open more server connections than the server allows. ([#4181](https://github.com/TableProApp/TablePro/pull/4181))
- Typing or moving the caret near the end of a long SQL script lagged while the current statement was highlighted. ([#4181](https://github.com/TableProApp/TablePro/pull/4181))
- Opening Filter Values on a column with many distinct values froze the app while it sorted them. ([#4181](https://github.com/TableProApp/TablePro/pull/4181))
- Editing, adding or removing rows with Find open in a large result froze the app. ([#4181](https://github.com/TableProApp/TablePro/pull/4181))
- Exporting more than 5,000,000 rows from SAP HANA wrote only the first 5,000,000 and reported success. ([#4181](https://github.com/TableProApp/TablePro/pull/4181))
- Exporting a large Oracle table was far slower than the same export from other databases. ([#4181](https://github.com/TableProApp/TablePro/pull/4181))
- Column suggestions before FROM were slow to appear in schemas with many tables. ([#4181](https://github.com/TableProApp/TablePro/pull/4181))
- Browsing, filtering or exporting a large etcd prefix downloaded every key and value at once. ([#4181](https://github.com/TableProApp/TablePro/pull/4181))
- JSON import used several times the file's size in memory and silently skipped array items that were not objects. ([#4181](https://github.com/TableProApp/TablePro/pull/4181))
- Fetch All and large query results froze the window while their rows were loaded. ([#4181](https://github.com/TableProApp/TablePro/pull/4181))
- Reconnect used ${VAR} references in a connection as typed instead of resolving them. ([#4183](https://github.com/TableProApp/TablePro/pull/4183))
- MySQL and MariaDB connections on AWS IAM failed to reconnect after a dropped connection once the first token expired. ([#4183](https://github.com/TableProApp/TablePro/pull/4183))
- Upgrading from an old release could delete saved queries or query history when copying them failed. ([#4184](https://github.com/TableProApp/TablePro/pull/4184))
- ChatGPT sign-in failed if any other request reached its callback port, and waited 5 minutes after you denied access. ([#4184](https://github.com/TableProApp/TablePro/pull/4184))
- A damaged linked folder index left linked SQL files and their keywords missing until the file was deleted. ([#4184](https://github.com/TableProApp/TablePro/pull/4184))
- An AI chat tool call whose arguments did not parse ran with empty arguments. ([#4184](https://github.com/TableProApp/TablePro/pull/4184))
- A damaged MCP activity log stopped recording MCP activity until the file was deleted. ([#4184](https://github.com/TableProApp/TablePro/pull/4184))
- A damaged query history or saved queries file left both empty and silently stopped saving anything. ([#4184](https://github.com/TableProApp/TablePro/pull/4184))
- The first MCP activity after each launch could be missing from the activity log. ([#4184](https://github.com/TableProApp/TablePro/pull/4184))
- A request from an MCP client using the bridge could be cancelled when the bridge renewed its credential. ([#4184](https://github.com/TableProApp/TablePro/pull/4184))
- Deleting a Local only connection removed its passwords from your other devices that still sync it. ([#4184](https://github.com/TableProApp/TablePro/pull/4184))
- Snowflake browser sign-in failed when any other request reached its local callback port. ([#4184](https://github.com/TableProApp/TablePro/pull/4184))
- A taken local port made an SSH tunnel sign in twice, asking for the passphrase or TOTP code again. ([#4184](https://github.com/TableProApp/TablePro/pull/4184))
- A synced change CloudKit failed to deliver during a pull was skipped for good instead of arriving on the next sync. ([#4184](https://github.com/TableProApp/TablePro/pull/4184))
- Vault OIDC sign-in ended early when any other request reached its callback port. ([#4184](https://github.com/TableProApp/TablePro/pull/4184))
- A damaged query history file on iPhone or iPad was replaced by the next query run. ([#4184](https://github.com/TableProApp/TablePro/pull/4184))
- A startup command that failed, such as SET ROLE, left the session running without it and nothing said so. ([#4185](https://github.com/TableProApp/TablePro/pull/4185))
- The ClickHouse Parts tab hid its list and toolbar after a cancelled or failed partition action. ([#4185](https://github.com/TableProApp/TablePro/pull/4185))
- Dropping or detaching a ClickHouse partition failed on tables partitioned by several columns or not at all. ([#4185](https://github.com/TableProApp/TablePro/pull/4185))
- Exporting more than 5,000,000 MongoDB documents wrote the first 5,000,000 and reported success. ([#4185](https://github.com/TableProApp/TablePro/pull/4185))
- Moving the caret in a long MongoDB or Redis query re-read the whole document every time. ([#4185](https://github.com/TableProApp/TablePro/pull/4185))
- A value of __DEFAULT__ was saved as the column default when duplicating a row or typing it into a cell. ([#4185](https://github.com/TableProApp/TablePro/pull/4185))
- CSV export with a decimal comma rewrote text values that looked like decimals, such as a version 1.10. ([#4185](https://github.com/TableProApp/TablePro/pull/4185))
- Running SET with NX or XX in the Redis console showed OK when the key was not written. ([#4185](https://github.com/TableProApp/TablePro/pull/4185))
- TablePro could quit when the Copilot language server exited while TablePro was sending it a message. ([#4185](https://github.com/TableProApp/TablePro/pull/4185))
- Data sync wrote an empty Oracle BLOB as NULL, which a NOT NULL column refused. ([#4185](https://github.com/TableProApp/TablePro/pull/4185))
- Moving the caret next to a bracket far below the visible text could crash the editor. ([#4185](https://github.com/TableProApp/TablePro/pull/4185))
- Pressing Stop as a MySQL tab closed could crash the app. ([#4185](https://github.com/TableProApp/TablePro/pull/4185))
- Run Current and the gutter cut a SQL Server IF, WHILE or TRY...CATCH block at each semicolon inside it. ([#4185](https://github.com/TableProApp/TablePro/pull/4185))
- Copy as SQL wrote DuckDB and Oracle binary values that DuckDB stored as text and Oracle rejected. ([#4185](https://github.com/TableProApp/TablePro/pull/4185))
- Column and table suggestions on iPhone and iPad were rebuilt on every keystroke. ([#4185](https://github.com/TableProApp/TablePro/pull/4185))
- A table opened while another query waited for Safe Mode approval stayed empty with its loading indicator. ([#4185](https://github.com/TableProApp/TablePro/pull/4185))
- Saving while closing a window could close it over unsaved edits in another connection or tab. ([#4185](https://github.com/TableProApp/TablePro/pull/4185))
- Stopping a Teradata query ended the whole session, so volatile tables were lost and the next query failed. ([#4185](https://github.com/TableProApp/TablePro/pull/4185))
- Add Rows in Shortcuts refused CSV with bracketed headers such as [id], as SQL Server exports them. ([#4185](https://github.com/TableProApp/TablePro/pull/4185))
- Cancelling the Safe Mode confirmation in an object editor or sheet showed an error. ([#4185](https://github.com/TableProApp/TablePro/pull/4185))
- Run Current split a PostgreSQL rule with several commands in parentheses at each semicolon. ([#4185](https://github.com/TableProApp/TablePro/pull/4185))
- Rewinding a save could fail on a unique key when an earlier edit in it had been undone before saving. ([#4185](https://github.com/TableProApp/TablePro/pull/4185))
- CSV export put a single quote before values starting with =, +, - or @ by default, which then stayed in imports. ([#4185](https://github.com/TableProApp/TablePro/pull/4185))
- Data sync and Copy as SQL wrote PostgreSQL binary values that stored other bytes with standard_conforming_strings off. ([#4185](https://github.com/TableProApp/TablePro/pull/4185))
- New Trigger and Edit Trigger opened at 13 pt instead of the size the Structure tab's DDL pane was zoomed to. ([#4185](https://github.com/TableProApp/TablePro/pull/4185))
- Rewind reported a row as missing when the save had changed its primary key. ([#4185](https://github.com/TableProApp/TablePro/pull/4185))
- Changing export or import options in another window changed a running export or import, or left foreign keys off. ([#4185](https://github.com/TableProApp/TablePro/pull/4185))
- Saving a Cassandra row that another client deleted recreated it with every other column empty. ([#4185](https://github.com/TableProApp/TablePro/pull/4185))
- A query parameter such as zip code 00123 was sent to Trino as the number 123. ([#4185](https://github.com/TableProApp/TablePro/pull/4185))
- Data sync and Copy as SQL wrote Redshift binary values in a form Redshift refused. ([#4185](https://github.com/TableProApp/TablePro/pull/4185))
- Applying user changes ran ALTER and password statements for a user staged for drop, and overcounted pending changes. ([#4185](https://github.com/TableProApp/TablePro/pull/4185))
- Copy to another database and Data Compare missed rows past a database's row limit without saying so. ([#4185](https://github.com/TableProApp/TablePro/pull/4185))
- Add Rows in Shortcuts refused a header that differed from its column's name only in case. ([#4185](https://github.com/TableProApp/TablePro/pull/4185))
- Duplicating an Elasticsearch document saved the copy with the id __DEFAULT__. ([#4190](https://github.com/TableProApp/TablePro/pull/4190))
- Integer, Decimal and Boolean query parameters, and codes such as 1E5, were sent to Trino by how the value looked. ([#4190](https://github.com/TableProApp/TablePro/pull/4190))
- Stopping a Teradata query in ANSI mode did not say that Teradata rolled back the open transaction. ([#4190](https://github.com/TableProApp/TablePro/pull/4190))
- Exporting a large Teradata, InfluxDB, SAP HANA or Memcached table loaded every row into memory first. ([#4190](https://github.com/TableProApp/TablePro/pull/4190))
- A long SAP HANA export failed when it ran past the query timeout. ([#4190](https://github.com/TableProApp/TablePro/pull/4190))
- Stopping a Memcached export left the connection closed until a reconnect. ([#4190](https://github.com/TableProApp/TablePro/pull/4190))
- Saving the text __DEFAULT__ in a SQL Server, Oracle, MongoDB or other driver-written table was refused. ([#4190](https://github.com/TableProApp/TablePro/pull/4190))
- A Teradata query with the row limit on read every row of the result. ([#4190](https://github.com/TableProApp/TablePro/pull/4190))
- Oracle TIMESTAMP WITH TIME ZONE values stored with a region name showed a placeholder instead of the time. ([#4190](https://github.com/TableProApp/TablePro/pull/4190))
- The chat sent a reasoning level that the model picked in the chat panel does not accept. ([#4191](https://github.com/TableProApp/TablePro/pull/4191))
- A new provider started with no model when its model list could not load yet. ([#4191](https://github.com/TableProApp/TablePro/pull/4191))
- The chat panel kept a provider's old model list after its key or Base URL changed in Settings. ([#4191](https://github.com/TableProApp/TablePro/pull/4191))
- Test Connection failed with a not found error when no model was picked yet. ([#4191](https://github.com/TableProApp/TablePro/pull/4191))
- A chat panel model picked for a removed provider was sent to the active provider. ([#4191](https://github.com/TableProApp/TablePro/pull/4191))
- OpenAI and xAI model lists offered embedding, speech and image models that cannot chat. ([#4191](https://github.com/TableProApp/TablePro/pull/4191))
- JSON import read UTF-16 and UTF-32 files, and files holding a single object, whole into memory. ([#4200](https://github.com/TableProApp/TablePro/pull/4200))
- Filter Values on a large column froze the window while it listed the values. ([#4200](https://github.com/TableProApp/TablePro/pull/4200))
- After a dropped connection reconnected, statements ran without the temporary tables or settings the old session had. ([#4200](https://github.com/TableProApp/TablePro/pull/4200))
- Typing a Find term in a large grid froze the window while every cell was searched. ([#4200](https://github.com/TableProApp/TablePro/pull/4200))
- A sidebar Refresh held up autocomplete, and each schema of a database kept its own background connection. ([#4200](https://github.com/TableProApp/TablePro/pull/4200))
- A chat reply cut off at the model's output limit gave no sign of it, and a tool call cut with it could run. ([#4200](https://github.com/TableProApp/TablePro/pull/4200))
- Grid edits to a row after another row's change saved out of order, failing saves such as a swap of unique values. ([#4200](https://github.com/TableProApp/TablePro/pull/4200))
- On iPad, a transaction rolled back in the background went unreported when another window reopened the connection first. ([#4201](https://github.com/TableProApp/TablePro/pull/4201))
- After a database switch on SQL Server on iOS, the schema list still showed the old database's schemas. ([#4201](https://github.com/TableProApp/TablePro/pull/4201))
- Text over 4 KB in an iOS query result could not be read in full or copied. ([#4201](https://github.com/TableProApp/TablePro/pull/4201))
- Oracle BINARY_DOUBLE, BINARY_FLOAT and BINARY_INTEGER values on iOS showed as BLOBs and could not be copied or searched. ([#4201](https://github.com/TableProApp/TablePro/pull/4201))
- A Redis value over 4 KB on iOS could never be read in full. ([#4201](https://github.com/TableProApp/TablePro/pull/4201))
- On iPad, Reconnect on the lost-connection screen moved the connection's other windows to the saved database and back. ([#4201](https://github.com/TableProApp/TablePro/pull/4201))
- Copy Row as SQL INSERT from an iOS query result quoted names the SQLite way on every engine. ([#4201](https://github.com/TableProApp/TablePro/pull/4201))
- An iOS connection could show Connected with no session after a failed switch back to its last database. ([#4201](https://github.com/TableProApp/TablePro/pull/4201))
- A DuckDB BLOB on iOS showed as base64 text, and saving an edit stored that text as the blob's bytes. ([#4201](https://github.com/TableProApp/TablePro/pull/4201))
- MySQL and MariaDB BOOLEAN columns showed as numbers in query results, and BIT(8) columns as booleans. ([#4205](https://github.com/TableProApp/TablePro/pull/4205))
- Sorting and highlight rules on boolean columns holding numbers compared them as text. ([#4207](https://github.com/TableProApp/TablePro/pull/4207))
- Run Current, the gutter, folding and SQL import split a SQL Server IF ... ELSE at a semicolon before the ELSE. ([#4210](https://github.com/TableProApp/TablePro/pull/4210))
- The rows after COPY FROM STDIN in a PostgreSQL script ran as SQL in the editor and in SQL import. ([#4210](https://github.com/TableProApp/TablePro/pull/4210))
- SQL import of a plain pg_dump file failed at its start, on the `\restrict` line current pg_dump versions write. ([#4210](https://github.com/TableProApp/TablePro/pull/4210))
- The editor read a MySQL DELIMITER line as SQL, so a routine between DELIMITER lines was cut at each semicolon. ([#4210](https://github.com/TableProApp/TablePro/pull/4210))
- A Claude Desktop, Cursor or Zed client showed twice in Connected Clients, and Disconnect cut off every other one. ([#4211](https://github.com/TableProApp/TablePro/pull/4211))
- The Claude Code setup command added TablePro to one project only, and broke on a path with a space. ([#4211](https://github.com/TableProApp/TablePro/pull/4211))
- Claude Agent lost its database tools silently, and pairing failed with a vague message, when a token was not saved. ([#4211](https://github.com/TableProApp/TablePro/pull/4211))
- Generate Token did nothing when the token could not be saved, and the MCP port took any number. ([#4211](https://github.com/TableProApp/TablePro/pull/4211))
- The new token sheet showed the hidden token in its setup snippet. ([#4211](https://github.com/TableProApp/TablePro/pull/4211))
- Closed agent sessions kept their transcripts and schema in memory until TablePro quit. ([#4212](https://github.com/TableProApp/TablePro/pull/4212))
- Picking another file in the Import dialog while a .gz file was still opening could import the first file. ([#4212](https://github.com/TableProApp/TablePro/pull/4212))
- An agent session restored at launch could lose its conversation the next time another session was saved. ([#4212](https://github.com/TableProApp/TablePro/pull/4212))
- Claude Agent replies appeared only once finished, and a long reply never finished. ([#4212](https://github.com/TableProApp/TablePro/pull/4212))
- Opening a .gz file, or checking the Copilot and Cloud SQL Proxy helpers, held the whole file in memory. ([#4212](https://github.com/TableProApp/TablePro/pull/4212))
- Open tabs were written to disk every 30 seconds and on every tab switch even when nothing had changed. ([#4212](https://github.com/TableProApp/TablePro/pull/4212))
- An execution log TablePro could not read was overwritten by a new one instead of being kept. ([#4212](https://github.com/TableProApp/TablePro/pull/4212))
- An MCP client could start a transaction over an open one, which on MySQL commits the open one. ([#4214](https://github.com/TableProApp/TablePro/pull/4214))
- A refresh turned a selected cell or cell range into whole selected rows. ([#4214](https://github.com/TableProApp/TablePro/pull/4214))
- Closing, disconnecting or quitting did not mention an open transaction it was about to roll back. ([#4214](https://github.com/TableProApp/TablePro/pull/4214))
- The Structure tab accepted a foreign key whose column and referenced column counts differ. ([#4214](https://github.com/TableProApp/TablePro/pull/4214))
- The Server Dashboard's refresh interval was not shown in your language. ([#4214](https://github.com/TableProApp/TablePro/pull/4214))
- An MCP insert_rows call that failed partway inside an open transaction left its earlier rows pending. ([#4214](https://github.com/TableProApp/TablePro/pull/4214))
- On DuckDB and PGlite, saving a structure, a new table or a trigger committed a transaction left open. ([#4214](https://github.com/TableProApp/TablePro/pull/4214))
- Clear Query, loading a query, AI apply and inserting a saved query could not be undone. ([#4214](https://github.com/TableProApp/TablePro/pull/4214))
- Commit and Roll Back in the transaction bar refused after any background read on the connection. ([#4214](https://github.com/TableProApp/TablePro/pull/4214))
- The transaction bar's Commit button did not follow a Safe Mode change until the next statement. ([#4214](https://github.com/TableProApp/TablePro/pull/4214))
- Typing in a second window of a connection waited up to 30 seconds to be saved. ([#4214](https://github.com/TableProApp/TablePro/pull/4214))
- Copying rows as JSON on iOS turned text that looked like a number or true and false into numbers and booleans. ([#4215](https://github.com/TableProApp/TablePro/pull/4215))
- On iPad, a row delete confirmed after another window switched schema deleted the same key in that schema. ([#4215](https://github.com/TableProApp/TablePro/pull/4215))
- Paging an iOS PostgreSQL or ClickHouse table without a sort repeated and skipped rows. ([#4215](https://github.com/TableProApp/TablePro/pull/4215))
- Each query run on iOS paused the app while it reread and rewrote the whole query history. ([#4215](https://github.com/TableProApp/TablePro/pull/4215))
- On iOS, a PostgreSQL Roll Back or a typed SET search_path left the schema menu on a schema the session had left. ([#4215](https://github.com/TableProApp/TablePro/pull/4215))
- Searching an iOS table for a name with an apostrophe found nothing with Smart Punctuation on. ([#4215](https://github.com/TableProApp/TablePro/pull/4215))
- A USE run in the iOS Query tab moved where Tables tab edits, deletes, truncates and drops landed. ([#4215](https://github.com/TableProApp/TablePro/pull/4215))
- Copilot ran one metadata query per table when an editor opened, thousands on a large database. ([#4218](https://github.com/TableProApp/TablePro/pull/4218))
- Copilot resent the whole script and schema on every keystroke, and stopped suggesting after a tab switch. ([#4218](https://github.com/TableProApp/TablePro/pull/4218))
- Vim section and paragraph motions froze on long scripts, and j and k slowed down as a script grew. ([#4218](https://github.com/TableProApp/TablePro/pull/4218))
- The query history panel lagged on very long saved queries. ([#4218](https://github.com/TableProApp/TablePro/pull/4218))
- Moving the caret in the query editor redrew the whole window. ([#4218](https://github.com/TableProApp/TablePro/pull/4218))
- Typing lagged in large SQL scripts while code folding was on. ([#4218](https://github.com/TableProApp/TablePro/pull/4218))
- The assistant saw a generic error instead of the database's message when a query failed. ([#4219](https://github.com/TableProApp/TablePro/pull/4219))
- A large MCP or assistant query result on PostgreSQL, MySQL, SQLite, DuckDB or ClickHouse could use up memory. ([#4219](https://github.com/TableProApp/TablePro/pull/4219))
- A tunnel or proxy helper's error could lose its lines when they ended in CRLF or held non-ASCII text. ([#4219](https://github.com/TableProApp/TablePro/pull/4219))
- Stopping the assistant during a write reported a failure while the write went on and committed. ([#4219](https://github.com/TableProApp/TablePro/pull/4219))
- A conversation left while a tool card waited reopened with Run buttons that did nothing. ([#4219](https://github.com/TableProApp/TablePro/pull/4219))
- MongoDB pages sorted by a column with repeated values no longer repeat or skip documents. ([#4220](https://github.com/TableProApp/TablePro/pull/4220))
- Editing an Elasticsearch text or keyword value that reads as a JSON array no longer stores an array. ([#4220](https://github.com/TableProApp/TablePro/pull/4220))
- Elasticsearch edits and deletes of documents indexed with custom routing no longer fail or change another document. ([#4220](https://github.com/TableProApp/TablePro/pull/4220))
- Kafka pages from the newest message no longer skip messages in topics with transactions or compaction. ([#4220](https://github.com/TableProApp/TablePro/pull/4220))
- Changing a Memcached item's flags no longer writes back the value the grid loaded. ([#4220](https://github.com/TableProApp/TablePro/pull/4220))
- Editing a MongoDB number no longer changes its type to the one most of the column holds. ([#4220](https://github.com/TableProApp/TablePro/pull/4220))
- Browsing a Redis database no longer reads every string value whole. ([#4220](https://github.com/TableProApp/TablePro/pull/4220))
- Cassandra and ScyllaDB edits and undone deletes no longer remove the time to live of the cells they write. ([#4220](https://github.com/TableProApp/TablePro/pull/4220))
- SurrealDB edits and deletes of a record whose id is a UUID, array or object now change that record. ([#4220](https://github.com/TableProApp/TablePro/pull/4220))
- Redis, Cassandra and Bigtable keys that start with a byte order mark are no longer edited or deleted as another key. ([#4220](https://github.com/TableProApp/TablePro/pull/4220))
- Importing true, false, yes or no into a boolean column failed on MySQL and SQL Server and stored text on SQLite. ([#4221](https://github.com/TableProApp/TablePro/pull/4221))
- XLSX export of more than about 2.1 million rows wrote sheets past Excel's row limit. ([#4221](https://github.com/TableProApp/TablePro/pull/4221))
- Binary values exported to CSV, JSON or XLSX imported back as hex or Base64 text instead of the bytes. ([#4221](https://github.com/TableProApp/TablePro/pull/4221))
- Copy as IN Clause wrote TRUE and FALSE for SQL Server bit columns and left out binary values. ([#4221](https://github.com/TableProApp/TablePro/pull/4221))
- CSV and JSON import dropped rows of all NULL values, the way their own export writes them, and reported success. ([#4221](https://github.com/TableProApp/TablePro/pull/4221))
- Parquet export dropped the UTC offset of timestamps and times with time zone. ([#4221](https://github.com/TableProApp/TablePro/pull/4221))
- Copying a binary cell copied only its first 64 bytes, and pasting it back wrote the hex text instead of the bytes. ([#4221](https://github.com/TableProApp/TablePro/pull/4221))
- Deleting a custom slash command or resetting all keyboard shortcuts happened on one click. ([#4222](https://github.com/TableProApp/TablePro/pull/4222))
- A connections file that could not be read loaded as an empty library, and the next save or sync wrote over it. ([#4222](https://github.com/TableProApp/TablePro/pull/4222))
- Removing an AI provider from its sheet asked twice. ([#4222](https://github.com/TableProApp/TablePro/pull/4222))
- Copying or exporting a large ER diagram as an image could freeze TablePro and use gigabytes of memory. ([#4222](https://github.com/TableProApp/TablePro/pull/4222))
- Remove on a plugin that failed to load deleted it at once, with no confirmation, bundled plugins included. ([#4222](https://github.com/TableProApp/TablePro/pull/4222))
- Oracle SQL exports wrote no primary keys, so every foreign key in the dump failed on restore. ([#4223](https://github.com/TableProApp/TablePro/pull/4223))
- Copying, transferring or comparing a large PostgreSQL, MySQL or SQL Server table held all of it in memory. ([#4223](https://github.com/TableProApp/TablePro/pull/4223))
- Saving edits on a Teradata connection in ANSI mode failed and discarded the editor's uncommitted changes. ([#4223](https://github.com/TableProApp/TablePro/pull/4223))
- Importing or copying into Oracle stored text such as 00123 as 123, and national text as question marks. ([#4223](https://github.com/TableProApp/TablePro/pull/4223))
- SAP HANA exports wrote large objects over 64 MiB cut short without reporting it. ([#4223](https://github.com/TableProApp/TablePro/pull/4223))
- Run All of a Teradata script that creates a table and then uses it failed with error 3932. ([#4223](https://github.com/TableProApp/TablePro/pull/4223))
- The MySQL structure view could show another table's check constraint. ([#4223](https://github.com/TableProApp/TablePro/pull/4223))
- PostgreSQL DDL of a partitioned table dropped each partition's own indexes, checks and defaults. ([#4223](https://github.com/TableProApp/TablePro/pull/4223))
- SQL Server table DDL and SQL exports dropped computed columns, identity seeds, checks and composite foreign keys. ([#4223](https://github.com/TableProApp/TablePro/pull/4223))
- Changing a SQL Server column's type in the structure editor reset its collation to the database default. ([#4223](https://github.com/TableProApp/TablePro/pull/4223))
- Cancelling a DuckDB export inside an open transaction could abort that transaction. ([#4223](https://github.com/TableProApp/TablePro/pull/4223))
- A connection first opened on a table or query from a link never saved its tabs, so they were lost at quit. ([#4225](https://github.com/TableProApp/TablePro/pull/4225))
- Changing a query tab's database while its query ran put the old database's rows under the new one, and Save wrote there. ([#4225](https://github.com/TableProApp/TablePro/pull/4225))
- Truncate and Copy in one window acted on the table selected in another window of the same connection. ([#4225](https://github.com/TableProApp/TablePro/pull/4225))
- Switching tabs, Clear Query, loading from history or applying an AI rewrite wiped the SQL editor's undo history. ([#4225](https://github.com/TableProApp/TablePro/pull/4225))
- Stop on Run All dropped the results and history of the statements that had already run. ([#4225](https://github.com/TableProApp/TablePro/pull/4225))
- Showing an earlier result read in another schema moved the query tab back to that schema. ([#4225](https://github.com/TableProApp/TablePro/pull/4225))
- A save reported success for an edited row that was deleted elsewhere or hidden by a row-level security policy. ([#4226](https://github.com/TableProApp/TablePro/pull/4226))
- Deleting more than 100 rows in one save failed part way on Cloudflare D1. ([#4226](https://github.com/TableProApp/TablePro/pull/4226))
- Restore Previous Values overwrote changes made to a row after the restore was reviewed. ([#4226](https://github.com/TableProApp/TablePro/pull/4226))
- Pasting CSV removed the spaces inside quoted fields. ([#4226](https://github.com/TableProApp/TablePro/pull/4226))
- Duplicate on the row menu copied only the first of the selected rows. ([#4226](https://github.com/TableProApp/TablePro/pull/4226))
- A structure save that stopped part way lost a staged drop and re-add of a column with the same name. ([#4226](https://github.com/TableProApp/TablePro/pull/4226))
- Edits typed while a save was running were wiped when the save finished. ([#4226](https://github.com/TableProApp/TablePro/pull/4226))
- Editing a formatted JSON value in the row inspector or the JSON editor saved it on one line. ([#4226](https://github.com/TableProApp/TablePro/pull/4226))
- Cmd+Z after Undo Delete on the row menu deleted the row again. ([#4226](https://github.com/TableProApp/TablePro/pull/4226))
- Undoing a cell typed back to its value kept Restore Previous Values from bringing the old value back. ([#4226](https://github.com/TableProApp/TablePro/pull/4226))
- Pasting rows replaced every pasted primary key with DEFAULT, even a key the server cannot fill. ([#4226](https://github.com/TableProApp/TablePro/pull/4226))
- Copying, comparing or exporting a large SQLite, Oracle, Teradata, Cassandra or cloud table held all of it in memory. ([#4227](https://github.com/TableProApp/TablePro/pull/4227))
- Switching schema on iOS kept the previous schema's row count in the table pager. ([#4228](https://github.com/TableProApp/TablePro/pull/4228))
- Share Results and Copy Results on iOS froze the screen while they formatted a large result. ([#4228](https://github.com/TableProApp/TablePro/pull/4228))
- Going past the last page of an iOS table before its row count arrived showed it as empty with a wrong total. ([#4228](https://github.com/TableProApp/TablePro/pull/4228))
- Snowflake leaked two network sessions each time a pooled connection opened. ([#4229](https://github.com/TableProApp/TablePro/pull/4229))
- Every write another app made to a SQLite file reloaded the sidebar, even when the schema stayed the same. ([#4229](https://github.com/TableProApp/TablePro/pull/4229))
- An open SSH tunnel woke the Mac five times a second while TablePro sat idle. ([#4229](https://github.com/TableProApp/TablePro/pull/4229))
- Saving any file in a linked SQL folder re-read every SQL file in it. ([#4229](https://github.com/TableProApp/TablePro/pull/4229))
- Each switch back to TablePro re-read every theme file and ran Git in each linked SQL folder. ([#4229](https://github.com/TableProApp/TablePro/pull/4229))
- The Server Dashboard kept querying the server while its window was minimized, hidden or covered. ([#4229](https://github.com/TableProApp/TablePro/pull/4229))
- A connection with a credential profile signed in without the profile's credentials when it used a tunnel. ([#4230](https://github.com/TableProApp/TablePro/pull/4230))
- A refused SQL Server login showed a generic message instead of the server's reason. ([#4230](https://github.com/TableProApp/TablePro/pull/4230))
- A Vault database role leased a new user on every sign-in, so a database slow to load users never accepted one. ([#4230](https://github.com/TableProApp/TablePro/pull/4230))
- Quitting TablePro left every Vault database lease alive until it expired. ([#4230](https://github.com/TableProApp/TablePro/pull/4230))
- Moving from row to row with the inspector open was slow. ([#4231](https://github.com/TableProApp/TablePro/pull/4231))
- An ER diagram with hundreds of related tables took seconds to open, reset its layout or switch to Compact Mode. ([#4231](https://github.com/TableProApp/TablePro/pull/4231))
- Scrolling a result with large binary values stuttered. ([#4231](https://github.com/TableProApp/TablePro/pull/4231))
- Vim mode `dl`, `dh` and `cl` did nothing and left the operator waiting for the next key. ([#4236](https://github.com/TableProApp/TablePro/pull/4236))
- Vim mode commands such as `x`, `r`, `h` and `l` split emoji and accented letters, and `f` with an emoji closed the app. ([#4236](https://github.com/TableProApp/TablePro/pull/4236))
- An unquoted `begin` column in a one-statement MySQL procedure or event swallowed the rest of the script. ([#4236](https://github.com/TableProApp/TablePro/pull/4236))
- Remove Invisible Characters changed the text in a string that followed a non-breaking or zero-width space. ([#4240](https://github.com/TableProApp/TablePro/pull/4240))
- Saving an edit that matched no row reported success on MySQL, MariaDB, SQL Server, Oracle, Snowflake and Dameng. ([#4242](https://github.com/TableProApp/TablePro/pull/4242))
- An Always Allow grant let the assistant's query tool run on a Read-Only connection. ([#4244](https://github.com/TableProApp/TablePro/pull/4244))
- Fetch All ran its query again without Safe Mode's check, so a level raised since the first run did not apply. ([#4244](https://github.com/TableProApp/TablePro/pull/4244))
- INSERT OVERWRITE, which empties the table first, was not treated as a destructive statement. ([#4244](https://github.com/TableProApp/TablePro/pull/4244))
- Copying, comparing or exporting a large Elasticsearch, Trino or MongoDB table held the whole table in memory. ([#4245](https://github.com/TableProApp/TablePro/pull/4245))
- An Elasticsearch export could leave out the documents of a shard that stopped answering, without an error. ([#4245](https://github.com/TableProApp/TablePro/pull/4245))
- Tabbing through a binary field in the inspector without changing it marked the row as edited. ([#4246](https://github.com/TableProApp/TablePro/pull/4246))
- Moving from row to row with the inspector open was slow with text, JSON, binary, image or geometry fields. ([#4246](https://github.com/TableProApp/TablePro/pull/4246))
- An MCP client's insert_rows reply never said that Manual Commit held the inserted rows. ([#4246](https://github.com/TableProApp/TablePro/pull/4246))
- On Teradata, every statement after an uncommitted change was refused, a typed COMMIT included. ([#4247](https://github.com/TableProApp/TablePro/pull/4247))
- On Teradata, saving two staged table drops failed, and Truncate sent a TRUNCATE statement Teradata does not have. ([#4247](https://github.com/TableProApp/TablePro/pull/4247))
- On Teradata ANSI sessions, structure edits, new tables, renames and drops were left uncommitted and could be lost. ([#4247](https://github.com/TableProApp/TablePro/pull/4247))
- Closing a connection under Manual Commit rolled back the edits you had just chosen to save. ([#4247](https://github.com/TableProApp/TablePro/pull/4247))
- On Teradata, Run All failed on the statement after a DDL statement instead of stopping and asking you to commit. ([#4247](https://github.com/TableProApp/TablePro/pull/4247))
- A TablePro opened only to serve MCP kept running after MCP refused it. ([#4247](https://github.com/TableProApp/TablePro/pull/4247))
- An SSH tunnel could stall every connection through it after a keep-alive met a full network buffer. ([#4248](https://github.com/TableProApp/TablePro/pull/4248))
- An open SSH tunnel woke TablePro twice a second for each connection and kept macOS from napping it. ([#4248](https://github.com/TableProApp/TablePro/pull/4248))
- A connection through an SSH tunnel could wait half a second for a reply while others were open. ([#4248](https://github.com/TableProApp/TablePro/pull/4248))
- A SQLite over SSH connection set to open the database on the server never connected. ([#4249](https://github.com/TableProApp/TablePro/pull/4249))
- A MySQL routine with a `SET` or `IF` body naming a `begin` column swallowed the rest of the script on Run All. ([#4254](https://github.com/TableProApp/TablePro/pull/4254))
- Remove Invisible Characters left a non-ASCII space between the two parts of a PostgreSQL string, so the query failed. ([#4254](https://github.com/TableProApp/TablePro/pull/4254))
- An etcd del with a range end or --from-key deleted only its first key. ([#4262](https://github.com/TableProApp/TablePro/pull/4262))
- Deleting a Weaviate row in the grid also deleted objects with the same ID in other collections. ([#4262](https://github.com/TableProApp/TablePro/pull/4262))
- Read-Only failed every query on MySQL before 5.6.5 and MariaDB before 10.0. ([#4264](https://github.com/TableProApp/TablePro/pull/4264))
- Read-Only refused every query while a transaction was open, as on MySQL and MariaDB with autocommit off. ([#4264](https://github.com/TableProApp/TablePro/pull/4264))
- TablePro could quit when the SQLite session on an SSH server ended while its connection stayed open. ([#4265](https://github.com/TableProApp/TablePro/pull/4265))
- A query on a SQLite file on an SSH server could wait forever after the session on the server ended. ([#4265](https://github.com/TableProApp/TablePro/pull/4265))
- Copying, comparing or exporting a large table from a SQLite file on an SSH server held the whole table in memory. ([#4265](https://github.com/TableProApp/TablePro/pull/4265))
- Copying, comparing or exporting a SQLite or libSQL table kept other programs from writing the file until it ended. ([#4278](https://github.com/TableProApp/TablePro/pull/4278))
- A read error while previewing or importing a SQL file quit TablePro instead of failing the import. ([#4279](https://github.com/TableProApp/TablePro/pull/4279))
- Importing a large SQL file held memory the size of the file while counting its statements or loading COPY rows. ([#4279](https://github.com/TableProApp/TablePro/pull/4279))

### Security

- The tablepro command and the MCP bridge could send their token to a program that replaced TablePro's socket. ([#4145](https://github.com/TableProApp/TablePro/pull/4145))
- tablepro export printed control codes stored in the database to the terminal, where they could run. ([#4145](https://github.com/TableProApp/TablePro/pull/4145))
- MCP argument completion listed a connection's databases and tables to a client that was not approved for it. ([#4174](https://github.com/TableProApp/TablePro/pull/4174))
- A Local only connection's newly saved passwords and keys still synced through iCloud Keychain. ([#4174](https://github.com/TableProApp/TablePro/pull/4174))
- Claude Agent could reach every saved connection through MCP instead of only the one the chat is on. ([#4174](https://github.com/TableProApp/TablePro/pull/4174))
- Deleting the connections.json tag file let an edited connection list run its password and tunnel commands. ([#4174](https://github.com/TableProApp/TablePro/pull/4174))
- MCP clients and the AI assistant could read masked values through a renamed column, a query plan or an error message. ([#4178](https://github.com/TableProApp/TablePro/pull/4178))
- When the saved SSH host keys could not be read, a server whose key had changed was offered as a new server to trust. ([#4179](https://github.com/TableProApp/TablePro/pull/4179))
- A shared Elasticsearch, Kafka or MongoDB connection could mint an AWS IAM token on this Mac and send it to its servers. ([#4183](https://github.com/TableProApp/TablePro/pull/4183))
- A shared connection could send an AWS IAM token to its author's server through a host like 127.0.0.1.example.com. ([#4183](https://github.com/TableProApp/TablePro/pull/4183))
- A connection deleted on another device left its passwords and other secrets in this Mac's Keychain. ([#4184](https://github.com/TableProApp/TablePro/pull/4184))
- A plugin could load with any valid signature when TablePro's signing requirement failed to build. ([#4184](https://github.com/TableProApp/TablePro/pull/4184))
- Another app on the Mac could take the IPv6 side of a sign-in callback port and receive the browser's redirect. ([#4184](https://github.com/TableProApp/TablePro/pull/4184))
- Plugin secure fields could stay in plain text in connections.json after the upgrade that moves them to the Keychain. ([#4184](https://github.com/TableProApp/TablePro/pull/4184))
- Browsing a Memcached cache with a key holding a line break could run a second command on the server. ([#4190](https://github.com/TableProApp/TablePro/pull/4190))
- Marking a connection Local only left its passwords in iCloud Keychain on your other devices. ([#4200](https://github.com/TableProApp/TablePro/pull/4200))
- Deleting a connection on iOS left its decrypted client private key in a file on the device. ([#4215](https://github.com/TableProApp/TablePro/pull/4215))
- The assistant's list_connections sent every saved connection's host and database to the AI provider. ([#4219](https://github.com/TableProApp/TablePro/pull/4219))
- Claude Agent could run queries and read rows in Ask mode. ([#4219](https://github.com/TableProApp/TablePro/pull/4219))
- Read-Only Safe Mode ran a query that called a function which writes data. ([#4219](https://github.com/TableProApp/TablePro/pull/4219))
- MCP clients could read the query history and tabs of connections the user had denied or never approved. ([#4219](https://github.com/TableProApp/TablePro/pull/4219))
- An MCP client could read files through a DuckDB table function or a file name used as a table. ([#4219](https://github.com/TableProApp/TablePro/pull/4219))
- Sign-in approvals through an SSH profile still held after the profile moved to another server. ([#4222](https://github.com/TableProApp/TablePro/pull/4222))
- Reset All Settings left iCloud password sync on until relaunch, though the Sync pane showed it off. ([#4222](https://github.com/TableProApp/TablePro/pull/4222))
- Always Allow was offered for a local link to a connection that goes through a proxy, tunnel command or SSH profile. ([#4222](https://github.com/TableProApp/TablePro/pull/4222))
- A reconnect TablePro started on its own could follow an edited SSH profile to another server under an open window. ([#4222](https://github.com/TableProApp/TablePro/pull/4222))
- Publishing a connection to the team library uploaded its tunnel command and startup commands. ([#4222](https://github.com/TableProApp/TablePro/pull/4222))
- Copied connection strings and MCP tokens were not marked concealed, so clipboard history apps could keep them. ([#4222](https://github.com/TableProApp/TablePro/pull/4222))
- Safe Mode missed a statement after a string glued to a name, such as `x$e'\\'` on PostgreSQL. ([#4236](https://github.com/TableProApp/TablePro/pull/4236))
- On SQL databases the assistant's Edit mode ran schema, privilege, session and transaction statements, such as GRANT. ([#4244](https://github.com/TableProApp/TablePro/pull/4244))
- Read-Only on iPhone and iPad ran a query that called a function which writes data. ([#4244](https://github.com/TableProApp/TablePro/pull/4244))
- Safe Mode and MCP missed a PostgreSQL statement hidden after a `BEGIN ATOMIC` body that selects `begin atomic`. ([#4254](https://github.com/TableProApp/TablePro/pull/4254))
- AI Edit mode refuses schema, privilege and session commands on MongoDB, Redis, Neo4j and every other engine. ([#4260](https://github.com/TableProApp/TablePro/pull/4260))
- Read-Only blocks an Oracle or Dameng function called without parentheses, and a SurrealDB fn:: call. ([#4260](https://github.com/TableProApp/TablePro/pull/4260))
- A Server Dashboard tile runs in the schema Read-Only checked, after any statement a query tab is running. ([#4262](https://github.com/TableProApp/TablePro/pull/4262))
- AI Edit mode refuses writes into ScyllaDB's audit log and Kafka topics of Schema Registry, Connect or Streams. ([#4262](https://github.com/TableProApp/TablePro/pull/4262))
- Replacing a Realtime Database top-level node, or an escaped Memcached flush_all, now counts as destructive. ([#4262](https://github.com/TableProApp/TablePro/pull/4262))


## [0.86.0](https://github.com/TableProApp/TablePro/releases/tag/v0.86.0) - 2026-11-09 [CRITICAL]

Sign in with a TablePro account to use your plan, see your devices and sync a team library. A license key from an earlier version moves into your account the first time the app opens.
A dropped connection keeps its rows while it reconnects, with Cancel, and every surface shows the same connection state.
Imports, exports, backups, restores and transfers share one progress sheet, and Quit, Close and Disconnect ask once about work still running.
Remote DuckDB connections can go through an SSH tunnel, Cloudflare Tunnel, SOCKS proxy or tunnel command, and now require the Token instead of secrets in ~/.duckdb.
A raw SQL filter can no longer run a second statement, and a DuckDB token no longer reaches another server that a later ATTACH names.
Sending feedback from inside the app is no longer available.

### Added

- A dropped connection keeps its rows and shows a reconnecting bar with Cancel, then Reconnect after 10 tries. ([#4001](https://github.com/TableProApp/TablePro/pull/4001))
- Settings > MCP offers Try Again when the server fails to start, and says when the port you set was in use. ([#4007](https://github.com/TableProApp/TablePro/pull/4007))
- Plugin installs and updates show their progress with Cancel, and a failed update stays in Settings with Try Again. ([#4009](https://github.com/TableProApp/TablePro/pull/4009))
- Quit, Close and Disconnect ask once, in one alert listing the restores, imports, exports and queries still running. ([#4009](https://github.com/TableProApp/TablePro/pull/4009))
- Downloading cloud-sql-proxy shows its progress with Cancel, and connecting says when it downloads. ([#4009](https://github.com/TableProApp/TablePro/pull/4009))
- Linked folders show what each scan found, and Settings > License > Team shows the team library's last refresh. ([#4009](https://github.com/TableProApp/TablePro/pull/4009))
- A notification when an agent session waits for your answer or its reply fails while you are elsewhere. ([#4009](https://github.com/TableProApp/TablePro/pull/4009))
- Remote DuckDB connections can go through an SSH tunnel, Cloudflare Tunnel, SOCKS proxy or tunnel command. ([#4021](https://github.com/TableProApp/TablePro/pull/4021))
- Sign in with a TablePro account to unlock paid features, see your devices and sync a team library. ([#4045](https://github.com/TableProApp/TablePro/pull/4045))

### Changed

- The connections strip, Welcome, the switcher, menus and the iOS app show one connection state, only when it needs you. ([#4001](https://github.com/TableProApp/TablePro/pull/4001))
- The welcome window shows a license that needs attention and iCloud sync problems, each linking to the fix. ([#4005](https://github.com/TableProApp/TablePro/pull/4005))
- Plugins that could not load are listed in Settings > Extensions with the reason, Update, Try Again and Remove. ([#4007](https://github.com/TableProApp/TablePro/pull/4007))
- Notices, warnings and errors use the standard macOS look: color only on the symbol, with no tinted boxes, dots or chips. ([#4007](https://github.com/TableProApp/TablePro/pull/4007))
- Connection tags are edited in a token field: type a name to add or create a tag, and press Delete to remove one. ([#4007](https://github.com/TableProApp/TablePro/pull/4007))
- On iOS, a saved row no longer shows a toast, and NULL, Default and column types use standard buttons and text. ([#4007](https://github.com/TableProApp/TablePro/pull/4007))
- Imports, exports, backups, restores, transfers and copies share one progress sheet, and Escape asks before stopping. ([#4009](https://github.com/TableProApp/TablePro/pull/4009))
- A finished tab shows a checkmark and a failed one a red triangle, where both showed the same dot. ([#4009](https://github.com/TableProApp/TablePro/pull/4009))
- The MCP disconnect tool refuses while the connection has running work, unsaved changes or an open transaction. ([#4018](https://github.com/TableProApp/TablePro/pull/4018))
- Remote DuckDB connections now require the Token and no longer read secrets saved in ~/.duckdb. ([#4021](https://github.com/TableProApp/TablePro/pull/4021))
- etcd keys and values that are not UTF-8 show as hex, and a quoted `\xHH` in an etcd command writes that byte. ([#4023](https://github.com/TableProApp/TablePro/pull/4023))
- A license key from an earlier version moves into your TablePro account the first time the app opens. ([#4045](https://github.com/TableProApp/TablePro/pull/4045))

### Removed

- Sending feedback from inside the app is no longer available. ([#4045](https://github.com/TableProApp/TablePro/pull/4045))

### Fixed

- A failed connect showed as disconnected on the connections strip, and a lost connection as failed. ([#4001](https://github.com/TableProApp/TablePro/pull/4001))
- The toolbar lost the connection's name after a disconnect. ([#4001](https://github.com/TableProApp/TablePro/pull/4001))
- On iOS, a lost connection stopped reconnecting after one failed try. ([#4001](https://github.com/TableProApp/TablePro/pull/4001))
- Cancelling a reconnect after an SSH tunnel dropped did not stop it, and the connection could come back on its own. ([#4001](https://github.com/TableProApp/TablePro/pull/4001))
- Sync Now showed for iCloud problems that trying again cannot clear, such as a restricted account. ([#4005](https://github.com/TableProApp/TablePro/pull/4005))
- Try Again on a license check showed nothing when the check failed. ([#4005](https://github.com/TableProApp/TablePro/pull/4005))
- Pro features asked a license that could not be checked for 30 days, or was suspended, to buy a license. ([#4005](https://github.com/TableProApp/TablePro/pull/4005))
- Notes from MySQL and SQLite maintenance, such as an OPTIMIZE note or an integrity check problem, were never shown. ([#4007](https://github.com/TableProApp/TablePro/pull/4007))
- Settings > Notifications kept showing an old permission after it was changed in System Settings. ([#4007](https://github.com/TableProApp/TablePro/pull/4007))
- The MCP status said the port was in use whenever the failure text happened to contain 48. ([#4007](https://github.com/TableProApp/TablePro/pull/4007))
- A GitHub Copilot error showed only inside its provider sheet while the provider row said Not signed in. ([#4007](https://github.com/TableProApp/TablePro/pull/4007))
- Quitting left a restore or backup tool running in the background. ([#4009](https://github.com/TableProApp/TablePro/pull/4009))
- A team library pull kept connection settings it should have removed until TablePro restarted. ([#4009](https://github.com/TableProApp/TablePro/pull/4009))
- A restore's progress bar never moved. ([#4009](https://github.com/TableProApp/TablePro/pull/4009))
- Restores, comparisons and sync scripts never notified when they finished out of sight. ([#4009](https://github.com/TableProApp/TablePro/pull/4009))
- Importing from another app now keeps the TLS, key passphrases and extra connection files that app saved. ([#4015](https://github.com/TableProApp/TablePro/pull/4015))
- On iOS, the NULL button moved across the field when turned on while editing a row. ([#4018](https://github.com/TableProApp/TablePro/pull/4018))
- An export or table transfer kept running with no window after a disconnect that did not ask first. ([#4018](https://github.com/TableProApp/TablePro/pull/4018))
- The selected connection in the sidebar showed a blank white badge when it was lost or failed. ([#4018](https://github.com/TableProApp/TablePro/pull/4018))
- Restore Previous Values stayed enabled with nothing to restore, then only showed an alert. ([#4018](https://github.com/TableProApp/TablePro/pull/4018))
- The cell Filter menu added a second copy of a filter that was already running. ([#4019](https://github.com/TableProApp/TablePro/pull/4019))
- Changing a filter's operator kept the old Match Case setting, and Search All Rows matched case. ([#4019](https://github.com/TableProApp/TablePro/pull/4019))
- A filter that could not run, such as raw SQL with a comment, loaded every row while showing as applied. ([#4019](https://github.com/TableProApp/TablePro/pull/4019))
- Raw filter rows were offered on etcd, DynamoDB, Memcached, Weaviate, InfluxDB and Kafka, which cannot run them. ([#4019](https://github.com/TableProApp/TablePro/pull/4019))
- Loading a filter preset turned its same element rows into any element rows. ([#4019](https://github.com/TableProApp/TablePro/pull/4019))
- Raw SQL filters on SQL Server and Oracle failed with an invalid column error. ([#4019](https://github.com/TableProApp/TablePro/pull/4019))
- A page turn, sort or refresh ran filter edits that had not been applied. ([#4019](https://github.com/TableProApp/TablePro/pull/4019))
- Duplicate Filter dropped Match Case and the element scope, and put the cursor in the wrong row. ([#4019](https://github.com/TableProApp/TablePro/pull/4019))
- Switching a filter row between Raw SQL and a column hid the text you had typed. ([#4019](https://github.com/TableProApp/TablePro/pull/4019))
- MongoDB exports cut nested values at 10,000 characters. ([#4020](https://github.com/TableProApp/TablePro/pull/4020))
- MQL exports changed mixed-type fields, nested BSON values and stored nulls. ([#4020](https://github.com/TableProApp/TablePro/pull/4020))
- MQL exports lost special field names and changed numeric field order. ([#4020](https://github.com/TableProApp/TablePro/pull/4020))
- MQL exports lost empty collections and skipped some index and validator values. ([#4020](https://github.com/TableProApp/TablePro/pull/4020))
- A copied connection URL misread IPv6 hosts and dropped the settings after a database name holding # or ?. ([#4021](https://github.com/TableProApp/TablePro/pull/4021))
- Beancount and Memcached showed Database instead of Ledger or Server once their driver loaded. ([#4021](https://github.com/TableProApp/TablePro/pull/4021))
- Remote DuckDB connections ignored the SSL settings shown and could not trust a private CA or self-signed certificate. ([#4021](https://github.com/TableProApp/TablePro/pull/4021))
- Drop offered to ignore foreign key checks on DuckDB, ClickHouse, SQL Server, SurrealDB, Teradata and Beancount. ([#4021](https://github.com/TableProApp/TablePro/pull/4021))
- A remote DuckDB connection that could not download the Quack extension showed a misleading error. ([#4021](https://github.com/TableProApp/TablePro/pull/4021))
- etcd keys starting with `--` could not be saved or deleted from the grid. ([#4023](https://github.com/TableProApp/TablePro/pull/4023))
- An etcd range query with invalid page bounds could crash the app. ([#4023](https://github.com/TableProApp/TablePro/pull/4023))
- etcd `get`, `del` and `watch` with `--prefix` could reach keys outside the prefix when it ended in some non-ASCII text. ([#4023](https://github.com/TableProApp/TablePro/pull/4023))
- Saving an etcd key that ends in a zero width space or starts with a byte order mark changed a different key. ([#4023](https://github.com/TableProApp/TablePro/pull/4023))
- etcd commands could run without the read-only or delete limits set by the app. ([#4023](https://github.com/TableProApp/TablePro/pull/4023))
- Editing or deleting a non-UTF-8 etcd key changed a key named `<b64:…>`, and a rename saved a binary value as text. ([#4023](https://github.com/TableProApp/TablePro/pull/4023))
- etcd `get "" --prefix`, and exporting the root of a connection with no key prefix, failed with "key is not provided". ([#4023](https://github.com/TableProApp/TablePro/pull/4023))
- SQLite, libSQL, DuckDB and Beancount cut text at a NUL character when reading or saving it. ([#4024](https://github.com/TableProApp/TablePro/pull/4024))
- MongoDB edits and deletes could target the wrong document after reconnecting or switching databases. ([#4028](https://github.com/TableProApp/TablePro/pull/4028))
- MCP and AI chat could not confirm a DELETE without WHERE, leaving it blocked or routed through the wrong tool. ([#4029](https://github.com/TableProApp/TablePro/pull/4029))
- Stopping an import could misreport rollback, and opening another dialog could hide a running transfer. ([#4031](https://github.com/TableProApp/TablePro/pull/4031))
- The iPad app on a Mac crashing when you open a connection, or add or edit one. ([#4032](https://github.com/TableProApp/TablePro/pull/4032))
- Data dictionary exports could render names and comments as markup when Unicode characters joined punctuation. ([#4034](https://github.com/TableProApp/TablePro/pull/4034))
- SQL Server edits could target the wrong text key, and filters or SQL exports could change Unicode or line endings. ([#4035](https://github.com/TableProApp/TablePro/pull/4035))
- SQL Server edits on a char or varchar key could also change a row whose key differs only by characters like ß and ss. ([#4039](https://github.com/TableProApp/TablePro/pull/4039))
- Deleting or editing a Firebase node or collection whose name starts with a combining mark changed the name without it. ([#4040](https://github.com/TableProApp/TablePro/pull/4040))
- A value bound into a Databend query behind some comments or hints could land outside its quotes. ([#4041](https://github.com/TableProApp/TablePro/pull/4041))
- A Databend table with a backtick in its name opened, edited and exported as another table. ([#4041](https://github.com/TableProApp/TablePro/pull/4041))
- Editing or deleting a Databend row whose text held a NUL before digits could change a different row. ([#4041](https://github.com/TableProApp/TablePro/pull/4041))
- Read-Only and Safe Mode treated pg_background, pg_cron and TimescaleDB calls, drop_chunks included, as reads. ([#4043](https://github.com/TableProApp/TablePro/pull/4043))
- Safe Mode on Databend missed a DROP or other write hidden behind an optimizer hint, a comment or SETTINGS. ([#4044](https://github.com/TableProApp/TablePro/pull/4044))
- A StarRocks query parameter stored a form feed as the letter f, or failed after a comment ending in a carriage return. ([#4044](https://github.com/TableProApp/TablePro/pull/4044))

### Security

- A raw SQL filter could close its own parentheses and run a second statement, such as a DELETE. ([#4019](https://github.com/TableProApp/TablePro/pull/4019))
- A remote DuckDB token could reach another Quack server that a later ATTACH in the same session named. ([#4021](https://github.com/TableProApp/TablePro/pull/4021))


## [0.85.0](https://github.com/TableProApp/TablePro/releases/tag/v0.85.0) - 2026-11-04 [CRITICAL]

Neo4j, InfluxDB 2 and 3, Qdrant, Memcached and StarRocks connections, and KingbaseES with a downloadable driver.
Two to six query results show as tabs, and the Structure tab shows columns, indexes, foreign keys and checks on one page.
Masking rules hide column values in the grid, copies, exports, the AI assistant and MCP. Table Health finds bloat and unused indexes.
Routine Debugger steps through PL/pgSQL and PL/SQL, and Live Messages watches PostgreSQL notifications, Redis channels and Kafka topics.
Imported and synced connections ask before using cloud or Kerberos sign-ins, and PostgreSQL reads ~/.pgpass only when you turn it on.
Settings > Plugins is now Settings > Extensions. A .sql-formatter.json saved by 0.83 needs exporting again with sql-formatter's key names.

### Added

- Formatter settings for clause items, AND and OR position, and data type case. ([#3854](https://github.com/TableProApp/TablePro/pull/3854))
- Vim mode switches tabs with gt, gT, :tabnext and :tabprevious. ([#3854](https://github.com/TableProApp/TablePro/pull/3854))
- Connect to KingbaseES in PostgreSQL and Oracle compatibility modes with a downloadable driver. ([#3855](https://github.com/TableProApp/TablePro/pull/3855))
- In the export dialog, a database, schema or group row now sets Structure, Drop or Data for every object beneath it. ([#3857](https://github.com/TableProApp/TablePro/pull/3857))
- Copy To can stop and keep what ran, or skip a failing object and continue by @MrWeb. ([#3859](https://github.com/TableProApp/TablePro/pull/3859))
- Routine Debugger in Settings > Extensions: step through PL/pgSQL and Oracle PL/SQL routines with breakpoints. ([#3860](https://github.com/TableProApp/TablePro/pull/3860))
- Pick a column's character set and collation from the server's own list in Structure and Create Table. ([#3866](https://github.com/TableProApp/TablePro/pull/3866))
- Change a MySQL or MariaDB table's character set, collation and next AUTO_INCREMENT value in Structure > Options. ([#3866](https://github.com/TableProApp/TablePro/pull/3866))
- File > Discard Changes… discards staged structure or data edits after asking. ([#3872](https://github.com/TableProApp/TablePro/pull/3872))
- After 30 days of use without a license, a sheet asks once whether you would buy one, then at most every 90 days. ([#3922](https://github.com/TableProApp/TablePro/pull/3922))
- Two to six query results show as tabs above the grid, so switching takes one click. ([#3924](https://github.com/TableProApp/TablePro/pull/3924))
- Neo4j connections, with labels and relationship types in the sidebar and Cypher in the editor. ([#3925](https://github.com/TableProApp/TablePro/pull/3925))
- Connect to StarRocks with a downloadable driver, and browse its external catalogs, such as Iceberg, alongside default_catalog by @vbabenkoru. ([#3939](https://github.com/TableProApp/TablePro/pull/3939))
- Server Dashboard and Query Insights open with ⌥⇧⌘D and ⌥⇧⌘I, or from a connection's menu on the connections strip. ([#3957](https://github.com/TableProApp/TablePro/pull/3957))
- Table Health lists bloated tables, unused and redundant indexes, and missing keys in a PostgreSQL or MySQL database. ([#3958](https://github.com/TableProApp/TablePro/pull/3958))
- Rows of updatable PostgreSQL, MySQL, MariaDB and SQL Server views that show their table's primary key are editable. ([#3961](https://github.com/TableProApp/TablePro/pull/3961))
- Display As decodes igbinary and Avro values in binary columns, Avro with a schema file chosen for the column. ([#3962](https://github.com/TableProApp/TablePro/pull/3962))
- iPhone and iPad show table rows and query results in a grid with a pinned header and key column, beside the cards. ([#3963](https://github.com/TableProApp/TablePro/pull/3963))
- Qdrant support: browse collections, filter and sort points, edit payloads and vectors, and run REST requests. ([#3972](https://github.com/TableProApp/TablePro/pull/3972))
- InfluxDB 2 and 3 connections, with SQL, InfluxQL and Flux in the editor. ([#3976](https://github.com/TableProApp/TablePro/pull/3976))
- Masking rules hide matching column values in the grid, copies, exports, the AI assistant and MCP. ([#3978](https://github.com/TableProApp/TablePro/pull/3978))
- Display As decodes Protobuf with a .proto file chosen for the column, and Kafka values with a Schema Registry. ([#3979](https://github.com/TableProApp/TablePro/pull/3979))
- Memcached support: browse keys with values and TTLs, edit them in the grid, and run text protocol commands. ([#3980](https://github.com/TableProApp/TablePro/pull/3980))
- Live Messages module: watch PostgreSQL notifications, Redis channels and Kafka topics as messages arrive. ([#3981](https://github.com/TableProApp/TablePro/pull/3981))
- Connection windows show Relaunch to Update in the title bar when an update or plugin update is ready. ([#3993](https://github.com/TableProApp/TablePro/pull/3993))
- People without a license see a Black Friday offer on the Welcome window: 40% off Pro until December 1. ([#3995](https://github.com/TableProApp/TablePro/pull/3995))
- iPhone and iPad open Cloudflare D1 connections, with the database picked from your account's list. ([#3998](https://github.com/TableProApp/TablePro/pull/3998))

### Changed

- .sql-formatter.json uses the npm sql-formatter key names, so export a rules file saved by 0.83 again. ([#3854](https://github.com/TableProApp/TablePro/pull/3854))
- Each export option is now its own column with a heading, and a table's checkbox only includes or excludes it. ([#3857](https://github.com/TableProApp/TablePro/pull/3857))
- Copy To's Stop and roll back now takes back the rows of every table, not only the one that failed by @MrWeb. ([#3859](https://github.com/TableProApp/TablePro/pull/3859))
- Settings > Plugins is now Settings > Extensions. ([#3860](https://github.com/TableProApp/TablePro/pull/3860))
- The Structure tab shows columns, indexes, foreign keys and checks on one page, with the inspector editing them. ([#3872](https://github.com/TableProApp/TablePro/pull/3872))
- DuckDB connections run DuckDB 2.0, and a .duckdb file TablePro creates stays readable by DuckDB 1.x. ([#3928](https://github.com/TableProApp/TablePro/pull/3928))
- A dragged field in the row inspector keeps its height per column, not for every field of its kind by @vbabenkoru. ([#3975](https://github.com/TableProApp/TablePro/pull/3975))
- The paid plan is now called Pro across the app, matching the pricing page. ([#3989](https://github.com/TableProApp/TablePro/pull/3989))
- The disk image opens to a window with TablePro beside the Applications folder, ready to drag. ([#3990](https://github.com/TableProApp/TablePro/pull/3990))
- Importing an Excel file reads date and time cells as dates and times, as the Data Files window shows them. ([#3991](https://github.com/TableProApp/TablePro/pull/3991))
- Settings picks the update channel from a Stable or Beta menu, and the Welcome window always shows the version. ([#3993](https://github.com/TableProApp/TablePro/pull/3993))
- An imported Google service account key must be the key itself; a path to a key file is left for you to choose again.
- Imported and synced connections ask once before signing in with AWS, Microsoft, Google or Kerberos logins on this Mac.
- PostgreSQL reads ~/.pgpass only when Use ~/.pgpass is on.
- Through a tunnel, Verify CA and Verify Identity now check the certificate and need its CA file.
- Through a tunnel, an SSL mode the driver cannot check there is refused before connecting, naming the modes it can use.

### Fixed

- The sidebar no longer freezes the window for a moment when a very large table list first loads. ([#3849](https://github.com/TableProApp/TablePro/pull/3849))
- The Vim "_ register overwriting the clipboard and the other registers. ([#3854](https://github.com/TableProApp/TablePro/pull/3854))
- Format Query changing SQL with brackets, dollar bodies, GO or DELIMITER lines, operators like @> or window ORDER BY. ([#3854](https://github.com/TableProApp/TablePro/pull/3854))
- Format Query doing nothing on a statement too large to format, without saying why. ([#3854](https://github.com/TableProApp/TablePro/pull/3854))
- The "is not empty" filter found no rows on Oracle, and both empty filters failed on a CLOB column. ([#3855](https://github.com/TableProApp/TablePro/pull/3855))
- Space over a database and its rows in the export or backup list toggled the rows twice. ([#3857](https://github.com/TableProApp/TablePro/pull/3857))
- Switching an SQL export to CSV and back dropped routines, triggers, sequences and types from the list. ([#3857](https://github.com/TableProApp/TablePro/pull/3857))
- An MQL export with Data off showed its progress stuck at 0 rows. ([#3857](https://github.com/TableProApp/TablePro/pull/3857))
- A saved export selection made under another format came back with every option turned on. ([#3857](https://github.com/TableProApp/TablePro/pull/3857))
- The export dialog's Structure, Drop and Data headings sat off their checkboxes and were never translated. ([#3857](https://github.com/TableProApp/TablePro/pull/3857))
- Opening a query tab, or loading a query, from a query tab left the keyboard in the grid or sidebar. ([#3857](https://github.com/TableProApp/TablePro/pull/3857))
- A format change that reloaded the export list dropped each table's row filter. ([#3857](https://github.com/TableProApp/TablePro/pull/3857))
- SQL import and Ignore foreign key checks left a SQLite connection enforcing foreign keys afterwards by @MrWeb. ([#3859](https://github.com/TableProApp/TablePro/pull/3859))
- After a Copy To into PostgreSQL failed creating a schema, the next Copy To or Compare on that database could fail by @MrWeb. ([#3859](https://github.com/TableProApp/TablePro/pull/3859))
- Copy To read a whole database one table at a time before showing the review by @MrWeb. ([#3859](https://github.com/TableProApp/TablePro/pull/3859))
- Copy To stopped with a foreign key error on MySQL tables that reference each other or themselves by @MrWeb. ([#3859](https://github.com/TableProApp/TablePro/pull/3859))
- Duplicating a PostgreSQL database failed when a table referenced one in another schema by @MrWeb. ([#3859](https://github.com/TableProApp/TablePro/pull/3859))
- Compare & Sync on MySQL and PostgreSQL wrote tables in name order instead of parents first by @MrWeb. ([#3859](https://github.com/TableProApp/TablePro/pull/3859))
- Disabling foreign key checks on PostgreSQL without superuser failed the import or aborted the open transaction by @MrWeb. ([#3859](https://github.com/TableProApp/TablePro/pull/3859))
- Create Table on MySQL wrote utf8mb4_unicode_ci instead of the database's own default collation. ([#3866](https://github.com/TableProApp/TablePro/pull/3866))
- The MariaDB table list showed no character set for tables on a uca1400 collation. ([#3866](https://github.com/TableProApp/TablePro/pull/3866))
- Changing a column's character set saved without asking first, though characters can be lost. ([#3866](https://github.com/TableProApp/TablePro/pull/3866))
- Changing a MySQL text column to a numeric type failed with a syntax error about CHARACTER SET. ([#3866](https://github.com/TableProApp/TablePro/pull/3866))
- New Database and Duplicate Database on MariaDB 10.10 and later did not offer the uca1400 collations. ([#3866](https://github.com/TableProApp/TablePro/pull/3866))
- Editing a column on MariaDB removed its CHECK constraint, the JSON validity check included. ([#3866](https://github.com/TableProApp/TablePro/pull/3866))
- Create Table offered MySQL storage engines the server does not have. ([#3866](https://github.com/TableProApp/TablePro/pull/3866))
- Refreshing the Structure tab, or saving in it, did not read check constraints again. ([#3872](https://github.com/TableProApp/TablePro/pull/3872))
- Making a column part of the primary key in the Structure tab did not change the table's key. ([#3872](https://github.com/TableProApp/TablePro/pull/3872))
- Create Table read foreign key targets from the sidebar's database instead of the tab's. ([#3872](https://github.com/TableProApp/TablePro/pull/3872))
- Edit > Undo in the Structure tab did not name the change and stayed enabled with nothing to undo. ([#3872](https://github.com/TableProApp/TablePro/pull/3872))
- The selection in the Structure tab moved to another column after a reload or a sort. ([#3872](https://github.com/TableProApp/TablePro/pull/3872))
- Switching a table from Structure to Data dimmed Save Changes while structure edits were still staged. ([#3872](https://github.com/TableProApp/TablePro/pull/3872))
- One failed read blanked every Structure tab, and a failed Triggers read showed No Triggers. ([#3872](https://github.com/TableProApp/TablePro/pull/3872))
- Undo Delete on an edited column in the Structure tab dropped the edit made before the delete. ([#3872](https://github.com/TableProApp/TablePro/pull/3872))
- MySQL and MariaDB indexes offered a Condition the server drops. ([#3872](https://github.com/TableProApp/TablePro/pull/3872))
- The Welcome window offering What’s New after opening an older version, and again after going back to the newer one by @sedax90. ([#3878](https://github.com/TableProApp/TablePro/pull/3878))
- What’s New opening on iPhone and iPad after installing an older TestFlight build by @sedax90. ([#3878](https://github.com/TableProApp/TablePro/pull/3878))
- A script's error banner stayed over the results of the statements that succeeded. ([#3924](https://github.com/TableProApp/TablePro/pull/3924))
- Closing or clearing a result dropped its unsaved cell edits without asking. ([#3924](https://github.com/TableProApp/TablePro/pull/3924))
- Closing a result jumped to the last result instead of the one beside it. ([#3924](https://github.com/TableProApp/TablePro/pull/3924))
- Long result names were cut through an emoji. ([#3924](https://github.com/TableProApp/TablePro/pull/3924))
- Close Result Tab emptied a table tab, and Previous Result and Next Result stayed enabled with nowhere to go. ([#3924](https://github.com/TableProApp/TablePro/pull/3924))
- A new run numbered its results from 1 even when pinned results already used those numbers. ([#3924](https://github.com/TableProApp/TablePro/pull/3924))
- Dismissing a failed statement's error turned its result into a success message. ([#3924](https://github.com/TableProApp/TablePro/pull/3924))
- Backing up or restoring a DuckDB database with foreign keys as a .duckdb file failed. ([#3928](https://github.com/TableProApp/TablePro/pull/3928))
- Undo in the AI chat composer undid a Structure, Users & Roles or ER diagram edit instead of the typing. ([#3957](https://github.com/TableProApp/TablePro/pull/3957))
- Close Connection with Save closed over unsaved edits in tabs other than the one in front. ([#3957](https://github.com/TableProApp/TablePro/pull/3957))
- Save at the close prompt closed before inspector edits were written, so a failed write went unreported. ([#3957](https://github.com/TableProApp/TablePro/pull/3957))
- In Agent mode, menu commands and shortcuts acted on the hidden browse tabs, grid and sidebar. ([#3957](https://github.com/TableProApp/TablePro/pull/3957))
- Refresh did nothing on the Server Dashboard, Query Insights, Users & Roles and object source tabs. ([#3958](https://github.com/TableProApp/TablePro/pull/3958))
- An expanded field in the row inspector collapsed when another row was selected by @vbabenkoru. ([#3975](https://github.com/TableProApp/TablePro/pull/3975))
- Dragging a field's resize handle in the row inspector snapped back a few points into the drag by @vbabenkoru. ([#3975](https://github.com/TableProApp/TablePro/pull/3975))
- The SQLite restore confirmation said existing objects get the dump's data, though the restore stops at the first error. ([#3984](https://github.com/TableProApp/TablePro/pull/3984))
- A crafted Excel, CSV or compressed file could hang TablePro or fill memory and disk. ([#3991](https://github.com/TableProApp/TablePro/pull/3991))
- Malformed replies from Kafka, Teradata, Redis, Neo4j, Trino and other servers could crash TablePro. ([#3991](https://github.com/TableProApp/TablePro/pull/3991))
- An update downloaded in the background gave no sign until TablePro quit. ([#3993](https://github.com/TableProApp/TablePro/pull/3993))
- Relaunching from Settings could leave two copies of TablePro running when the quit was cancelled. ([#3993](https://github.com/TableProApp/TablePro/pull/3993))
- A Snowflake connect that fails on the network no longer forgets the cached SSO or MFA token. ([#3996](https://github.com/TableProApp/TablePro/pull/3996))
- A connection switched to SQLite or DuckDB on iPhone and iPad still dialing the SSH tunnel it had before. ([#3998](https://github.com/TableProApp/TablePro/pull/3998))
- Cloudflare D1 queries with no LIMIT downloading every row, which fails once the result passes 50 MB. ([#3998](https://github.com/TableProApp/TablePro/pull/3998))
- Cloudflare D1 connection failures reading "Failed to connect" instead of the cause, such as an expired token. ([#3998](https://github.com/TableProApp/TablePro/pull/3998))
- Truncate Table on a SQLite connection on iPhone and iPad failing with a syntax error. ([#3998](https://github.com/TableProApp/TablePro/pull/3998))
- Saving a binary value to Cloudflare D1 storing its base64 text instead of the bytes. ([#3998](https://github.com/TableProApp/TablePro/pull/3998))
- A Cloudflare D1 database past the first 1,000 in an account not found by name or missing from the switcher. ([#3998](https://github.com/TableProApp/TablePro/pull/3998))
- Cloudflare D1 values sent as arrays, such as BLOBs, showing as NULL. ([#3998](https://github.com/TableProApp/TablePro/pull/3998))
- Filtering a Cloudflare D1 table by a long text value failing with "LIKE or GLOB pattern too complex". ([#3998](https://github.com/TableProApp/TablePro/pull/3998))
- A query on a table or column named fetch skipping the row limit. ([#3998](https://github.com/TableProApp/TablePro/pull/3998))
- A keyless save matched no row when a PostGIS coordinate had more than 15 decimal places.
- An enum or other new type column could read as plain text for the rest of the session after a cancelled query.
- Geometry and geography values showed as hex after CREATE EXTENSION postgis until you reconnected.
- New Kafka connections showing Verify Identity while connecting without TLS.

### Security

- A Beancount BQL query starting with a dash could read any local file, including from MCP and AI tools.
- A Cassandra function body holding $$ or a crafted type name could add a statement to its definition.
- A DuckDB macro name, or a MySQL routine made under another sql_mode, could add statements to Copy To and sync.
- A DuckDB name quoted in backticks hiding a statement from Safe Mode and read-only external clients.
- A Kafka DROP TOPIC behind a comma or a Greek question mark skipping the confirmation MCP clients need.
- A MongoDB statement from an MCP client could drop data or run server-side JavaScript without the confirmation it needs.
- A MySQL value ending in a backslash could end its literal early in a saved sync script, MCP export or copied INSERT.
- A NUL character in an imported connection value could quit the app when it started a backup, tunnel or other tool.
- A PostgreSQL E'' string continued on the next line hiding a statement from Safe Mode and read-only external clients.
- A SELECT INTO written right after a number passing as a read in Safe Mode and for external clients.
- A SQL Server batch opening with SHOW, HELP, INFO, EXPLAIN or DESCRIBE, which runs a procedure, passing as a read.
- A SQL Server column name holding ] could end its quoting in the table DDL and run the rest as SQL.
- A SQL file or a functional index read under NO_BACKSLASH_ESCAPES could run text from inside a string.
- A Snowflake account written as an address sending a cached sign-in token to another server.
- A Snowflake or Vault server opening a file or another app's link during browser sign-in.
- A Trino or Presto query parameter after a ? in a comment or a quoted name could run as SQL.
- A Weaviate DELETE with a tab or other space after the verb skipping the destructive prompt.
- A column default or type a SQL Server, MySQL 5.7, SAP HANA or Trino server reported could run as SQL in copied DDL.
- A comment in a SQLite, libSQL or D1 table definition could add statements to a SQL export.
- A connection file imported with Replace sending a saved password to a server the file named.
- A connection file or synced password naming a Google key file on this Mac signing in with that key.
- A connection from a file, link or team library signing in with this Mac's AWS, Microsoft, Google or Kerberos login.
- A question mark in a quoted name could bind a value as SQL on Teradata, and in backtick or bracket names.
- A read from an MCP client, AppleScript or the assistant writing data on PostgreSQL, MySQL, SQLite, DuckDB or ClickHouse.
- A shared connection sending values of TablePro's environment variables to its server without asking.
- A tampered plugin registry replacing an installed plugin with an older release.
- AWS, Microsoft, AI provider and license requests following a redirect to another server with their keys.
- An ALTER that drops a column after a line break, tab, comma or parenthesis running without the destructive prompt.
- An SSH host or user with a Greek question mark or varia could run commands through a Match exec line in ~/.ssh/config.
- An imported or shared connection carrying settings TablePro sets itself, or fields this version does not know.
- Another account on the Mac could answer the MCP bridge after TablePro quit.
- CockroachDB connections could run a version() or count() function another user planted in a schema on the path.
- Deleting or editing a MongoDB row whose _id held a toEJSON field could change a different document.
- MCP browse_table and count_rows reading rows without the confirmation Safe Mode asks for.
- MCP confirmations not naming the database a statement runs in, or the values insert_rows writes.
- MongoDB on iPhone and iPad not checking the server's name through SSH with Verify Identity.
- Oracle EXPLAIN PLAN INTO a table, which inserts the plan, passing as a read for read-only external clients.
- PostgreSQL crosstab, connectby, xpath_table and pg_import_system_collations, and DuckDB query(), passing as reads.
- Safe Mode on iPhone and iPad passing server file reads, such as pg_read_file and LOAD_FILE, as reads.
- Setting a PostgreSQL sequence past its column could run an operator the database owner planted ahead of pg_catalog.
- Shortcuts listing tables and adding rows on iPhone and iPad while TablePro was locked.
- Shortening DynamoDB point-in-time recovery, or an UpdateTable setting the app does not know, passing as a plain write.
- SurrealDB REMOVE TABLE, Snowflake REMOVE, and MySQL or Oracle PURGE or RESET MASTER skipping the destructive prompt.
- Table Health, a primary key change in Structure or a backup could run a function planted in a PostgreSQL schema as you.
- Table names, Copilot tool results and iPhone server errors reaching the system log in clear.
- The assistant's confirm_destructive_operation running statements that read server files or run server code.
- Verify CA and Verify Identity checking no certificate when connecting through an SSH, Cloudflare or other tunnel.
- With Python Beancount, a ledger could run code with Run Ledger Plugins off, through a bundled plugin or a nearby file.


## [0.84.0](https://github.com/TableProApp/TablePro/releases/tag/v0.84.0) - 2026-11-03

Find and Replace work in every data grid, with Match Case, Whole Words, regular expressions and a column scope.
Click a sorted header to reverse it or Option-click to add a sort key. Frozen columns sort, resize and reorder from their own headers.
A cell value with a line break or over 256 characters opens in an editor anchored to the cell.
The sidebar, Open Quickly, autocomplete and AI chat no longer stall on databases with tens of thousands of tables.
Procedures and Functions load on MySQL 5.x and MariaDB servers with many routines, and MariaDB packages open.
Save Changes has its own toolbar section, and panes switch views with native tabs.

### Changed

- The AI chat Tables menu lists the first 100 tables; type @ in the message to find any other. ([#3830](https://github.com/TableProApp/TablePro/pull/3830))
- MCP list_indexes reads a whole schema's indexes in one query where the database supports it. ([#3830](https://github.com/TableProApp/TablePro/pull/3830))
- Find works in every data grid, with Match Case, Whole Words, Regular Expression, a column scope and Replace. ([#3833](https://github.com/TableProApp/TablePro/pull/3833))
- A cell value with a line break or over 256 characters opens in an editor anchored to the cell. ([#3833](https://github.com/TableProApp/TablePro/pull/3833))
- Clicking a sorted column header reverses the sort; Option-click adds a sort key and Don't Sort is in the header menu. ([#3833](https://github.com/TableProApp/TablePro/pull/3833))
- Right-clicking a cell outside the selection acts on that cell and leaves the selection where it was. ([#3833](https://github.com/TableProApp/TablePro/pull/3833))
- Frozen columns sort, resize and reorder from their own headers at any scroll position. ([#3833](https://github.com/TableProApp/TablePro/pull/3833))
- A theme that leaves out the data grid header or selected text colors uses the macOS colors instead of its grid colors. ([#3837](https://github.com/TableProApp/TablePro/pull/3837))
- Connecting with a downloaded driver such as Oracle no longer freezes the window while the driver loads. ([#3842](https://github.com/TableProApp/TablePro/pull/3842))
- Filtering the sidebar on a database with many schemas or tables responds faster. ([#3842](https://github.com/TableProApp/TablePro/pull/3842))
- Opening a connection on saved tabs and filtering a large sidebar pause the window less. ([#3846](https://github.com/TableProApp/TablePro/pull/3846))
- Save Changes sits in its own toolbar section, and panes switch views with native tabs across the app. ([#3851](https://github.com/TableProApp/TablePro/pull/3851))
- Typing in the sidebar filter no longer redraws the editor and results on every keystroke. ([#3876](https://github.com/TableProApp/TablePro/pull/3876))
- Open Quickly no longer redraws the whole sidebar when it finishes listing the tables of every schema. ([#3888](https://github.com/TableProApp/TablePro/pull/3888))
- Open Quickly opens faster after the first time in a window. ([#3888](https://github.com/TableProApp/TablePro/pull/3888))
- Open Quickly opens faster the first time after launch. ([#3889](https://github.com/TableProApp/TablePro/pull/3889))
- The sidebar search responds faster on a database with many schemas. ([#3889](https://github.com/TableProApp/TablePro/pull/3889))

### Fixed

- Test Connection and Retry on iPhone and iPad hanging when their screen closed before the SSH server asked. ([#3813](https://github.com/TableProApp/TablePro/pull/3813))
- Autocomplete offered nothing after a database name and a dot on MySQL, MariaDB and other engines without schemas. ([#3830](https://github.com/TableProApp/TablePro/pull/3830))
- The sidebar, Open Quickly and autocomplete stalled on databases with tens of thousands of tables. ([#3830](https://github.com/TableProApp/TablePro/pull/3830))
- Sending an AI chat message froze the app on a database with thousands of tables. ([#3830](https://github.com/TableProApp/TablePro/pull/3830))
- Oracle and other one-row-per-schema sidebars could not select a schema row, so the keyboard could not open one. ([#3830](https://github.com/TableProApp/TablePro/pull/3830))
- Autocomplete could leave the best matching table name out on databases with more than 400 tables. ([#3830](https://github.com/TableProApp/TablePro/pull/3830))
- Searching the sidebar on Oracle waited seconds for other schemas' tables, longer over a slow network. ([#3830](https://github.com/TableProApp/TablePro/pull/3830))
- Autocomplete offered nothing after a schema name and a dot typed in another case. ([#3830](https://github.com/TableProApp/TablePro/pull/3830))
- Opening a connection or a query tab paused while every editor built a find bar nobody had opened yet. ([#3831](https://github.com/TableProApp/TablePro/pull/3831))
- The sidebar's List layout said No Results while the other schemas' tables were still loading. ([#3831](https://github.com/TableProApp/TablePro/pull/3831))
- Open Quickly said No results for a table in another schema while the sidebar was still loading the tables. ([#3831](https://github.com/TableProApp/TablePro/pull/3831))
- On Oracle with many schemas, the first sidebar search and Open Quickly waited up to two seconds for the table list. ([#3831](https://github.com/TableProApp/TablePro/pull/3831))
- A sidebar search read a table list that had failed to load again on every keystroke. ([#3831](https://github.com/TableProApp/TablePro/pull/3831))
- VoiceOver numbered rows from 1 on every page and did not name the column of the cell being edited. ([#3833](https://github.com/TableProApp/TablePro/pull/3833))
- Find Next selected the matching row but left the cell cursor in the previous column. ([#3833](https://github.com/TableProApp/TablePro/pull/3833))
- An edit, delete or paste under a value filter could land on a different row. ([#3833](https://github.com/TableProApp/TablePro/pull/3833))
- Copy Rows, Copy with Headers and Copy as JSON did nothing in a data file window. ([#3833](https://github.com/TableProApp/TablePro/pull/3833))
- After rows reloaded, the grid could show no selection while Delete and the inspector still acted on the old rows. ([#3833](https://github.com/TableProApp/TablePro/pull/3833))
- Switching tabs or Structure sub-tabs with a cell open could save the edit into the other tab. ([#3833](https://github.com/TableProApp/TablePro/pull/3833))
- A temporary table or the Structure tab could change a table's saved column widths and order. ([#3833](https://github.com/TableProApp/TablePro/pull/3833))
- Display As on a query result went back to the default format after Load More or a switch to another view. ([#3833](https://github.com/TableProApp/TablePro/pull/3833))
- The first search in a large Oracle or PostgreSQL sidebar waited for every schema's tables to load after the keystroke. ([#3834](https://github.com/TableProApp/TablePro/pull/3834))
- Opening a connection on a saved query tab froze the window while the tab's editor was built. ([#3834](https://github.com/TableProApp/TablePro/pull/3834))
- On MySQL 5.7 and earlier and MariaDB, a database listed the routines and events of one named in other letter case. ([#3840](https://github.com/TableProApp/TablePro/pull/3840))
- MariaDB packages showed under Functions and could not be opened. ([#3840](https://github.com/TableProApp/TablePro/pull/3840))
- Procedures and Functions failed to load on MySQL 5.x and MariaDB servers holding many routines. ([#3840](https://github.com/TableProApp/TablePro/pull/3840))
- Routine signatures longer than 1,024 bytes were cut off in the sidebar on MySQL. ([#3840](https://github.com/TableProApp/TablePro/pull/3840))
- Open Quickly and Jump to Column kept their results in memory after they closed. ([#3842](https://github.com/TableProApp/TablePro/pull/3842))
- Autocomplete after a schema name and a dot could list a same-named table's columns, or time out on Oracle. ([#3874](https://github.com/TableProApp/TablePro/pull/3874))


## [0.83.1](https://github.com/TableProApp/TablePro/releases/tag/v0.83.1) - 2026-11-01 [CRITICAL]

### Changed

- With CanonicalizeHostname, a DNS alias is followed only where CanonicalizePermittedCNAMEs allows it.

### Removed

- DuckDB Restore no longer accepts a folder of Parquet files, only a .duckdb file.

### Fixed

- A table tab could reload under an open cell and drop what you were typing after a save in another window. ([#3848](https://github.com/TableProApp/TablePro/pull/3848))
- Edits made to rows while a query or refresh was still loading new ones were discarded when it finished. ([#3848](https://github.com/TableProApp/TablePro/pull/3848))
- Table tabs ran their query again when you switched back to them or returned to TablePro from another app. ([#3848](https://github.com/TableProApp/TablePro/pull/3848))
- A table tab waiting for its connection could run the statement under the cursor in a query tab instead. ([#3848](https://github.com/TableProApp/TablePro/pull/3848))
- On iOS, a search or filter with a backslash on MySQL or ClickHouse, or with `[` on SQL Server, matched the wrong rows. ([#3906](https://github.com/TableProApp/TablePro/pull/3906))
- A DELETE with no WHERE running unconfirmed behind EXPLAIN ANALYZE, an unusual CTE, or a WHERE glued to a name. ([#3907](https://github.com/TableProApp/TablePro/pull/3907))
- CREATE OR REPLACE TABLE, SCHEMA or DATABASE replacing data without the confirmation DROP gets. ([#3907](https://github.com/TableProApp/TablePro/pull/3907))
- HTTP drivers such as Typesense following a server's redirect to another address with the connection's key. ([#3907](https://github.com/TableProApp/TablePro/pull/3907))
- Spanner, BigQuery and Teradata saving a grid change they could not key to the default schema's table. ([#3907](https://github.com/TableProApp/TablePro/pull/3907))
- Teradata showing each result one statement late after a statement hit the 20-second receive timeout. ([#3907](https://github.com/TableProApp/TablePro/pull/3907))
- DuckDB's Open the File Read-Only being ignored for a database not named .duckdb or .ddb. ([#3907](https://github.com/TableProApp/TablePro/pull/3907))
- T-SQL BULK INSERT and OPENROWSET, and MongoDB $_internalJs operators, passing the external file and code refusals. ([#3907](https://github.com/TableProApp/TablePro/pull/3907))
- Bigtable saving a grid change to another row when the key starts with a combining mark. ([#3907](https://github.com/TableProApp/TablePro/pull/3907))
- DuckDB Back Up to a .duckdb file, and DuckDB Restore, failed with "Cannot prepare multiple statements at once".
- Pull in a linked folder failing when the repository is a partial clone.

### Security

- A backslash in a Snowflake filter value could end its string literal and run the rest as SQL. ([#3906](https://github.com/TableProApp/TablePro/pull/3906))
- A Firebase Database URL with an encoded slash sending your Google access token to another host.
- A PostgreSQL or SQL Server database name could send Back Up or Restore, with its password, to another server.
- A PostgreSQL type named geometry or geography that PostGIS did not create could run its owner's code as you.
- A SQL export carrying a statement of its own in a cell value, a type name or a table comment when restored.
- A Typesense path with dot segments, or a Firebase or Bigtable request behind a comment, passing the read-only check.
- A credential profile in a shared connection file reading ~/.pgpass and sending the password to a host the file named.
- A name with a quote before an accent mark could run its own SQL when you browsed, searched or exported the table.
- A remote SQLite file path with a quote and a combining accent could run commands on the SSH server.
- A write after a CTE list, a Snowflake ->> chain, or inside a SurrealDB or CockroachDB SELECT passing as a read.
- ANALYZE TABLE, EXPLAIN PRAGMA and SQLite pragma_optimize passing as reads for read-only external clients.
- An imported SSH host or user could run commands through a Match exec line in ~/.ssh/config.
- An imported SSH host with a line break could make TablePro trust a host key for another server.
- Browsing a PostgreSQL schema could run a function or operator its owner planted there, with your privileges.
- CanonicalizeFallbackLocal no was ignored, and an SSH tunnel dialed the short host name anyway.
- CanonicalizeHostname followed any DNS alias, so DNS chose the host key an SSH tunnel was checked against.
- Cassandra and ScyllaDB connections through a tunnel signing in to other cluster nodes outside the tunnel.
- Dameng connections set to Required or a Verify mode connecting without TLS.
- EXPLAIN or DESCRIBE with a parenthesised query or a quoted option passing as a read for read-only MCP clients.
- File and URL reads through DuckDB, ClickHouse, quoted function names or VACUUM INTO passing the external check.
- Git status for a linked folder running filter and fetch commands set up in that folder's own Git configuration.
- Import Commands showing the first 300 characters of Startup SQL while keeping all of it.
- MCP clients and the assistant running statements past Read Only on Dameng behind a comment the driver read differently.
- MCP clients running DROP or server API calls unasked through grid requests on BigQuery, Elasticsearch and Typesense.
- MCP clients running DROP unasked on Trino and Presto behind a statement the driver split differently from the gate.
- MCP clients running statements or changing consistency past Read Only on Cassandra and ScyllaDB with a forged comment.
- MCP clients with read access running writes through browse_table or get_table_statistics with a crafted table name.
- MCP clients, the AI assistant and AppleScript running a second statement the Read Only and destructive checks missed.
- Open Project Folder filling a project's ${VAR} references from TablePro's own environment.
- Opening a crafted table on iPhone or iPad running a second statement on PostgreSQL, Redshift or SQL Server.
- Oracle Explain reading a PLAN_TABLE or V$ views planted in the tab's schema instead of Oracle's own.
- Restoring a DuckDB folder of Parquet files ran its schema.sql with file access, so the folder could write any file.
- Restoring a MySQL or MariaDB dump could run shell commands written in the .sql file.
- Restoring a SQLite dump could run shell commands written in the .sql file.
- SQL Server EXEC of a string, sp_executesql, OPENQUERY and OPENROWSET passing as reads or without the code check.
- SQL Server Verify CA and Verify Identity on iPhone and iPad connecting without checking the certificate.
- Secrets in a pasted MongoDB connection string saved outside the Keychain and carried by exports, links and sync.
- Shared connections reusing your Entra ID token, Snowflake CLI profile, MongoDB AWS credentials or Run Ledger Plugins.
- Teradata with SSL through a tunnel sending the password to port 443 on this Mac.
- Trino and Presto sending the password or token to another host the server named in its reply.
- iPhone and iPad Safe Mode letting DESC ANALYZE of a write, OPENQUERY and state-changing calls run as reads.


## [0.83.0](https://github.com/TableProApp/TablePro/releases/tag/v0.83.0) - 2026-10-26

Search Database finds a value in every table, Compare Results matches two results row by row, and Generate Rows fills a table with test data.
Users & Roles for SQL Server and Oracle, Server Dashboard for Oracle, MongoDB and Redis, and Explain plans for Oracle and SQL Server.
Sign in with Kerberos on PostgreSQL and MariaDB, through a HashiCorp Vault role, or with AWS IAM on Redshift.
MySQL and MariaDB no longer send a password in plain text to a server without TLS.
SSH tunnels drop SHA-1 key exchange, ssh-rsa, 3DES, Blowfish and RC4. A server that needs one gets an error naming it.
Vim mode moved to Settings > Editor > Key bindings, which adds Emacs. iPhone and iPad open MongoDB and ClickHouse.

### Added

- Facet picker in result charts that draws one chart per value of a column, with shared axes and one legend. ([#3593](https://github.com/TableProApp/TablePro/pull/3593))
- iPhone and iPad mark synced connections that only a Mac can open, and explain why on tap instead of connecting. ([#3680](https://github.com/TableProApp/TablePro/pull/3680))
- Query on iPhone and iPad runs the statement at the cursor or the selection, with Run All Statements in the Run menu. ([#3681](https://github.com/TableProApp/TablePro/pull/3681))
- Open Table in a foreign key preview on iPhone and iPad, which opens the referenced row in its table. ([#3682](https://github.com/TableProApp/TablePro/pull/3682))
- Connections through SSH jump hosts now open on iPhone and iPad, with a key for each hop. ([#3683](https://github.com/TableProApp/TablePro/pull/3683))
- Saved queries on iPhone and iPad, in folders, synced with the Mac through iCloud and carried in .tablepro files. ([#3684](https://github.com/TableProApp/TablePro/pull/3684))
- iPhone and iPad show JSON values indented, open them as text or a tree, and check JSON edits before Save. ([#3686](https://github.com/TableProApp/TablePro/pull/3686))
- iPhone and iPad show an open transaction on every section of its connection, with Commit and Roll Back. ([#3688](https://github.com/TableProApp/TablePro/pull/3688))
- Google Cloud IAM sign-in for MySQL and PostgreSQL connections on iPhone and iPad. ([#3689](https://github.com/TableProApp/TablePro/pull/3689))
- AWS IAM sign-in for MySQL, MariaDB, PostgreSQL and Redis connections on iPhone and iPad. ([#3689](https://github.com/TableProApp/TablePro/pull/3689))
- Table, column and keyword suggestions above the keyboard in the query editor on iPhone and iPad. ([#3690](https://github.com/TableProApp/TablePro/pull/3690))
- iPhone and iPad open ClickHouse connections, with browsing, queries and row editing. ([#3697](https://github.com/TableProApp/TablePro/pull/3697))
- A bar above every tab shows an open transaction with Commit and Roll Back, and the connections strip marks it. ([#3697](https://github.com/TableProApp/TablePro/pull/3697))
- iPhone and iPad show an open transaction on DuckDB and SQL Server. ([#3697](https://github.com/TableProApp/TablePro/pull/3697))
- A Query menu in the iPad menu bar, with Run Statement, Run All Statements, Stop and Clear Query. ([#3697](https://github.com/TableProApp/TablePro/pull/3697))
- AWS IAM Identity Center sign-ins renew with their refresh token instead of asking to sign in again. ([#3697](https://github.com/TableProApp/TablePro/pull/3697))
- SSH tunnels connect to servers that allow only post-quantum key exchange (mlkem768x25519-sha256). ([#3697](https://github.com/TableProApp/TablePro/pull/3697))
- iPhone and iPad offer the Mac's Preferred SSL mode, trying TLS first on MySQL, PostgreSQL and SQL Server. ([#3697](https://github.com/TableProApp/TablePro/pull/3697))
- Keyboard Interactive sign-in and TOTP codes for SSH tunnels on iPhone and iPad, answered from the app or asked of you. ([#3697](https://github.com/TableProApp/TablePro/pull/3697))
- Engine functions, operators, schema names and enum values in query suggestions on iPhone and iPad. ([#3697](https://github.com/TableProApp/TablePro/pull/3697))
- A connection blocked by the macOS Local Network permission now says so and offers to open System Settings. ([#3699](https://github.com/TableProApp/TablePro/pull/3699))
- A grid save stops before sending an UPDATE or DELETE with no WHERE clause, and names the table. ([#3700](https://github.com/TableProApp/TablePro/pull/3700))
- The delete confirmation lists the rows foreign keys delete, rewrite or protect in other tables before a save. ([#3703](https://github.com/TableProApp/TablePro/pull/3703))
- Tab switches show in Instruments under Points of Interest, and `TABLEPRO_TAB_SWITCH_TRACE=1` prints each one. ([#3705](https://github.com/TableProApp/TablePro/pull/3705))
- Settings > License lists every paid feature by plan and marks the plans your license includes. ([#3709](https://github.com/TableProApp/TablePro/pull/3709))
- Copy Path and Copy Relative Path for linked SQL files and folders, in their context menu and the File menu. ([#3711](https://github.com/TableProApp/TablePro/pull/3711))
- Presto connections through the Trino plugin, with their own entry in New Connection and `presto://` URLs. ([#3712](https://github.com/TableProApp/TablePro/pull/3712))
- Autocomplete offers columns of MATERIALIZED, VALUES and data-modifying CTEs, and SELECT aliases after ORDER BY. ([#3713](https://github.com/TableProApp/TablePro/pull/3713))
- Redshift connections sign in with AWS IAM, IAM Identity Center included, on clusters and Serverless. ([#3715](https://github.com/TableProApp/TablePro/pull/3715))
- Password commands fill in {host}, {port}, {user} and {database}, and can reuse their output for a set time. ([#3715](https://github.com/TableProApp/TablePro/pull/3715))
- A post-disconnect script runs once the session ends, after its pre-connect script ran. ([#3715](https://github.com/TableProApp/TablePro/pull/3715))
- Pre-connect scripts see the connection's host, port, user and database, and can run for up to 300 seconds. ([#3715](https://github.com/TableProApp/TablePro/pull/3715))
- Set the Cassandra and ScyllaDB consistency level per connection or with CONSISTENCY, and see it in the result footer. ([#3716](https://github.com/TableProApp/TablePro/pull/3716))
- Set Cells to Value… writes one typed value into every selected cell, and pasting one value fills them all. ([#3717](https://github.com/TableProApp/TablePro/pull/3717))
- Settings > Data picks the format Copy uses for rows, and Edit > Copy Special adds Copy Cell Value and the other formats. ([#3718](https://github.com/TableProApp/TablePro/pull/3718))
- Drop Type… on a type row drops it on PostgreSQL, SQL Server, Cassandra and ScyllaDB. ([#3719](https://github.com/TableProApp/TablePro/pull/3719))
- Cassandra and ScyllaDB list user-defined types under Types and offer them in the column type picker. ([#3719](https://github.com/TableProApp/TablePro/pull/3719))
- PostgreSQL connections can use Connect Using > Socket to reach a server on this Mac through its Unix socket. ([#3721](https://github.com/TableProApp/TablePro/pull/3721))
- PostgreSQL sequences appear in the sidebar with their owning column; Set Next Value and Edit Sequence change them. ([#3722](https://github.com/TableProApp/TablePro/pull/3722))
- Show a saved connection password after Touch ID, and test a password source without connecting. ([#3723](https://github.com/TableProApp/TablePro/pull/3723))
- pgvector cells show their first elements and dimension count, open in a viewer, and refuse a wrong length on Save. ([#3725](https://github.com/TableProApp/TablePro/pull/3725))
- Pin Tab keeps a tab at the front of the strip and open through Close Other Tabs, Close All Tabs and a relaunch. ([#3726](https://github.com/TableProApp/TablePro/pull/3726))
- Cells and value fields mark invisible characters, and the text window counts a value's characters and bytes. ([#3728](https://github.com/TableProApp/TablePro/pull/3728))
- Explain Query draws Oracle and SQL Server plans, estimated or actual, and SQL Server's warnings and missing indexes. ([#3730](https://github.com/TableProApp/TablePro/pull/3730))
- Snowflake, Oracle and PostgreSQL connections can complete table and column names in the case you type or pick. ([#3731](https://github.com/TableProApp/TablePro/pull/3731))
- Server Dashboard for Oracle, MongoDB and Redis, with sessions, metrics, slow queries and Cancel or Terminate. ([#3732](https://github.com/TableProApp/TablePro/pull/3732))
- Manage SQL Server and Oracle logins, users, roles and privileges in Users & Roles. ([#3733](https://github.com/TableProApp/TablePro/pull/3733))
- File > Export > Export Data Dictionary… writes every table's columns, keys, indexes and comments as Markdown or HTML. ([#3735](https://github.com/TableProApp/TablePro/pull/3735))
- Create and edit PostgreSQL enums, composites and domains under Types, and rename a type or drop it with Cascade. ([#3736](https://github.com/TableProApp/TablePro/pull/3736))
- Search Database finds every table and column holding a value, and opens a table filtered to the matching rows. ([#3737](https://github.com/TableProApp/TablePro/pull/3737))
- Export the ER diagram as SVG, PDF, Mermaid or Graphviz DOT, or copy it as Mermaid for Markdown. ([#3738](https://github.com/TableProApp/TablePro/pull/3738))
- Compare two query results row by row, matched on key columns or whole rows, from the result chooser or the View menu. ([#3739](https://github.com/TableProApp/TablePro/pull/3739))
- Format Query follows rules from Settings > Editor > Formatter, or from a .sql-formatter.json in a linked SQL folder. ([#3740](https://github.com/TableProApp/TablePro/pull/3740))
- Saved query keywords expand into fields that Tab moves between, with default text, mirrored names and choices. ([#3741](https://github.com/TableProApp/TablePro/pull/3741))
- Import a CSV, JSON or XLSX file into an existing table as Update, Insert or Update, or Insert, Skip Existing. ([#3743](https://github.com/TableProApp/TablePro/pull/3743))
- Import Data… takes several files or a folder and imports each into its own table in one run. ([#3745](https://github.com/TableProApp/TablePro/pull/3745))
- Temporary section in the sidebar lists the temporary tables of the current session, and opens them on that session. ([#3746](https://github.com/TableProApp/TablePro/pull/3746))
- SQLite, libSQL and DuckDB connections attach more database files on every connect, each listed in the sidebar. ([#3748](https://github.com/TableProApp/TablePro/pull/3748))
- Inline suggestions and Review, Explain, Optimize and Fix can run on Apple Intelligence, on the Mac itself. ([#3749](https://github.com/TableProApp/TablePro/pull/3749))
- Commit, pull and push a linked SQL folder from its menu in the Favorites sidebar. ([#3751](https://github.com/TableProApp/TablePro/pull/3751))
- Credential profiles can sign in through a HashiCorp Vault database role, with a new user per connection kept renewed. ([#3752](https://github.com/TableProApp/TablePro/pull/3752))
- Shortcuts actions on the Mac to open a connection, run a query and add rows to a table. ([#3753](https://github.com/TableProApp/TablePro/pull/3753))
- PostgreSQL and MariaDB connections sign in with Kerberos, from the ticket cache or a principal and password. ([#3754](https://github.com/TableProApp/TablePro/pull/3754))
- Saved queries can sit on the Server Dashboard as tiles that show a value, a table or a line, each on its own interval. ([#3755](https://github.com/TableProApp/TablePro/pull/3755))
- Emacs key bindings in the SQL editor: movement, kill and yank, Option+Y yank-pop, and a mark with an active region. ([#3756](https://github.com/TableProApp/TablePro/pull/3756))
- Edit the schema from the ER diagram: add and drop foreign keys and columns, open tables, and refresh in place. ([#3757](https://github.com/TableProApp/TablePro/pull/3757))
- Generate Rows… fills a table with test data that keeps its keys, enums and foreign keys, from a repeatable seed. ([#3759](https://github.com/TableProApp/TablePro/pull/3759))
- Freeze Up to This Column on the data grid header menu keeps leading columns in view while the rest scroll. ([#3760](https://github.com/TableProApp/TablePro/pull/3760))
- Display As decodes MessagePack and Protobuf in binary columns, and reads UUIDs stored by UUID_TO_BIN(uuid, 1). ([#3761](https://github.com/TableProApp/TablePro/pull/3761))
- Run a query from the shell with `tablepro query` and get the rows as CSV, TSV, JSON or a table. ([#3762](https://github.com/TableProApp/TablePro/pull/3762))
- Build a join query from the foreign keys between tables, from the Database menu or the ER diagram. ([#3763](https://github.com/TableProApp/TablePro/pull/3763))
- iPhone and iPad connect through the jump hosts, host names, ports and users a Mac read from its ~/.ssh/config. ([#3769](https://github.com/TableProApp/TablePro/pull/3769))
- View > Zoom In and Zoom Out (Cmd+= and Cmd+-) change the data grid's font size while a grid has focus. ([#3770](https://github.com/TableProApp/TablePro/pull/3770))
- MongoDB connections open on iPhone and iPad, with browsing, filters, search, document edits and shell queries. ([#3771](https://github.com/TableProApp/TablePro/pull/3771))

### Changed

- Editable inspector values and the binary dump sit in the same value well as read-only values in every theme. ([#3582](https://github.com/TableProApp/TablePro/pull/3582))
- The sidebar lists an object section only when the schema holds something of that kind. ([#3592](https://github.com/TableProApp/TablePro/pull/3592))
- TLS and SSH connections use OpenSSL 3.5.9. ([#3697](https://github.com/TableProApp/TablePro/pull/3697))
- Open Quickly lists tables in other schemas with one query on Oracle, Dameng, SAP HANA, Trino, CockroachDB and Redshift. ([#3708](https://github.com/TableProApp/TablePro/pull/3708))
- AI chat and inline suggestions send columns for the tables your question or query uses, not the first tables listed. ([#3750](https://github.com/TableProApp/TablePro/pull/3750))
- Vim mode moved to Settings > Editor > Key bindings, which offers Standard, Vim and Emacs. ([#3756](https://github.com/TableProApp/TablePro/pull/3756))
- MySQL and MariaDB tables with a primary key leave binary values over 64 KB unread until you open, copy or export them. ([#3758](https://github.com/TableProApp/TablePro/pull/3758))
- The welcome window's actions sit at the bottom of its sidebar, without the sync status or the active license badge. ([#3775](https://github.com/TableProApp/TablePro/pull/3775))
- An SSH error on a jump host names that jump host. ([#3779](https://github.com/TableProApp/TablePro/pull/3779))
- An SSH server that shares no key exchange, cipher or MAC with TablePro gets an error naming which one. ([#3779](https://github.com/TableProApp/TablePro/pull/3779))
- SSH tunnels no longer offer SHA-1 key exchange, ssh-rsa, SHA-1 and MD5 MACs, or 3DES, Blowfish and RC4 ciphers. ([#3782](https://github.com/TableProApp/TablePro/pull/3782))

### Fixed

- A dead-key quote in the SQL editor inserted three quotes, or deleted the closing quote when cancelled. ([#3579](https://github.com/TableProApp/TablePro/pull/3579))
- Undo after an accented or input method character left part of it behind or replayed each keystroke. ([#3579](https://github.com/TableProApp/TablePro/pull/3579))
- Double, triple or Shift-clicking while composing input method text deleted that text. ([#3579](https://github.com/TableProApp/TablePro/pull/3579))
- Editable values in the row inspector and array editor ignored the theme and drew a system box. ([#3582](https://github.com/TableProApp/TablePro/pull/3582))
- The row inspector's field area drew a gray surface that ignored the theme instead of the inspector's own background. ([#3590](https://github.com/TableProApp/TablePro/pull/3590))
- Line numbers in a read-only code view, such as EXPLAIN Raw, no longer draw over the toolbar above it. ([#3591](https://github.com/TableProApp/TablePro/pull/3591))
- Result chart labels were blank for empty text, and a NULL series merged with a literal "No value" series. ([#3593](https://github.com/TableProApp/TablePro/pull/3593))
- Result chart toolbar kept the previous result's notices after switching to a result with no numeric column. ([#3593](https://github.com/TableProApp/TablePro/pull/3593))
- Result charts and maps blanked to a spinner on every refresh, sort or page turn. ([#3593](https://github.com/TableProApp/TablePro/pull/3593))
- Result chart series changed color, symbol and dash when the rows were sorted or paged. ([#3593](https://github.com/TableProApp/TablePro/pull/3593))
- Result chart pickers went blank when their column was missing from the new result. ([#3593](https://github.com/TableProApp/TablePro/pull/3593))
- Table Info keeping the old comment after Edit Comment. ([#3595](https://github.com/TableProApp/TablePro/pull/3595))
- Table Info missing after opening a table, until the inspector was switched to the assistant and back. ([#3595](https://github.com/TableProApp/TablePro/pull/3595))
- Filter bar suggesting the fields of a same-named collection in another database. ([#3595](https://github.com/TableProApp/TablePro/pull/3595))
- Table Info showing a same-named table's numbers from another schema, or going empty after a rename. ([#3595](https://github.com/TableProApp/TablePro/pull/3595))
- In Dark, a read-only code view no longer shows a lighter band above and beside its text. ([#3596](https://github.com/TableProApp/TablePro/pull/3596))
- Show All Tables opens the listing as a read-only grid instead of an editor tab that ran nothing. ([#3674](https://github.com/TableProApp/TablePro/pull/3674))
- On macOS 15 and earlier, launching TablePro created a stray Application%20Support folder in ~/Library. ([#3677](https://github.com/TableProApp/TablePro/pull/3677))
- Edits on iPhone and iPad to a connection with SSL settings never reaching the Mac. ([#3680](https://github.com/TableProApp/TablePro/pull/3680))
- Redis commands on separate lines running as one command on iPhone and iPad. ([#3681](https://github.com/TableProApp/TablePro/pull/3681))
- A Redis command with an unclosed quote storing a cut value on iPhone and iPad instead of failing. ([#3681](https://github.com/TableProApp/TablePro/pull/3681))
- Foreign key previews on iPhone and iPad missing some keys and showing the wrong row for composite or cross-schema keys. ([#3682](https://github.com/TableProApp/TablePro/pull/3682))
- The row total on iPhone and iPad showing the unfiltered count when a filter applied during a slow count. ([#3682](https://github.com/TableProApp/TablePro/pull/3682))
- Filters on iPhone and iPad failing on SQL Server and matching the wrong rows for text that looks like a number. ([#3682](https://github.com/TableProApp/TablePro/pull/3682))
- Switching database on iPhone and iPad keeping the old table's rows, so a save could change a row in the new database. ([#3682](https://github.com/TableProApp/TablePro/pull/3682))
- Saving or deleting a row with a binary primary key on iPhone and iPad reported success without changing it. ([#3682](https://github.com/TableProApp/TablePro/pull/3682))
- A missing SSH username was reported as a wrong password or key on iPhone and iPad. ([#3683](https://github.com/TableProApp/TablePro/pull/3683))
- An SSH tunnel set to SSH Agent on the Mac could not sign in on iPhone and iPad. ([#3683](https://github.com/TableProApp/TablePro/pull/3683))
- A very large database port on a connection through an SSH tunnel crashed TablePro on iPhone and iPad. ([#3683](https://github.com/TableProApp/TablePro/pull/3683))
- TablePro could quit when a connection through an SSH tunnel closed while data was still arriving. ([#3683](https://github.com/TableProApp/TablePro/pull/3683))
- An SSH tunnel turned on in the iPhone or iPad form stayed off on the Mac. ([#3683](https://github.com/TableProApp/TablePro/pull/3683))
- Turning a sync category back on not bringing down what other devices added or edited while it was off. ([#3684](https://github.com/TableProApp/TablePro/pull/3684))
- A connection, group or tag deleted on iPhone or iPad coming back from iCloud before the deletion was uploaded. ([#3684](https://github.com/TableProApp/TablePro/pull/3684))
- Changes from other devices lost on iPhone and iPad when saving them failed during a sync. ([#3684](https://github.com/TableProApp/TablePro/pull/3684))
- Connection files without saved queries or nested groups did not open in TablePro for iPhone or in versions before 0.80. ([#3685](https://github.com/TableProApp/TablePro/pull/3685))
- An encrypted connection file that needs a newer TablePro asked for the passphrase again instead of showing the error. ([#3685](https://github.com/TableProApp/TablePro/pull/3685))
- After a save on iPhone and iPad, the row showed the typed values instead of what the database stored. ([#3686](https://github.com/TableProApp/TablePro/pull/3686))
- The number keyboard in Add Row on iPhone and iPad had no minus sign, so negative numbers could not be typed. ([#3686](https://github.com/TableProApp/TablePro/pull/3686))
- Clearing a MariaDB JSON field on iPhone and iPad saved an empty string instead of NULL. ([#3686](https://github.com/TableProApp/TablePro/pull/3686))
- Copying or exporting rows on iPhone and iPad wrote placeholder text for long and binary values. ([#3686](https://github.com/TableProApp/TablePro/pull/3686))
- Rows copied as JSON on iPhone and iPad were invalid when a value held a control character such as a form feed. ([#3686](https://github.com/TableProApp/TablePro/pull/3686))
- Typing a quote in a value or filter field on iPhone and iPad inserted a curly quote that broke JSON and SQL. ([#3686](https://github.com/TableProApp/TablePro/pull/3686))
- A delete on iPhone and iPad reported success when a long text key or a trigger left the row in the table. ([#3686](https://github.com/TableProApp/TablePro/pull/3686))
- Loading a full value on iPhone and iPad showed NULL when the row had been deleted elsewhere. ([#3686](https://github.com/TableProApp/TablePro/pull/3686))
- An SSH connection noticed that its server had stopped only after the second missed keep-alive. ([#3687](https://github.com/TableProApp/TablePro/pull/3687))
- Password sign-in on iPhone and iPad failed on SSH servers that ask for the password through keyboard-interactive. ([#3687](https://github.com/TableProApp/TablePro/pull/3687))
- An SSH server with no key exchange, cipher or MAC in common showed only an error number on iPhone and iPad. ([#3687](https://github.com/TableProApp/TablePro/pull/3687))
- A missing or wrong SSH key passphrase, or a security key, showed only an error number on iPhone and iPad. ([#3687](https://github.com/TableProApp/TablePro/pull/3687))
- An SSH server that asks for a second sign-in step looked like a wrong password on iPhone and iPad. ([#3687](https://github.com/TableProApp/TablePro/pull/3687))
- Oracle DDL such as CREATE TABLE left the connection reporting an open transaction that the DDL had already committed. ([#3688](https://github.com/TableProApp/TablePro/pull/3688))
- Returning to the app on iPhone and iPad dropped a PostgreSQL or DuckDB session whose transaction had failed. ([#3688](https://github.com/TableProApp/TablePro/pull/3688))
- A typed COMMIT after a failed PostgreSQL statement on iPhone and iPad reported success while the server kept nothing. ([#3688](https://github.com/TableProApp/TablePro/pull/3688))
- Saving a row on iPhone and iPad with MySQL autocommit off committed the session's pending changes. ([#3688](https://github.com/TableProApp/TablePro/pull/3688))
- A reconnect on iPhone and iPad went back to the connection's saved database and schema instead of the one in use. ([#3688](https://github.com/TableProApp/TablePro/pull/3688))
- Microsoft Entra ID sign-in failures on iPhone and iPad not saying why the sign-in failed. ([#3689](https://github.com/TableProApp/TablePro/pull/3689))
- AWS IAM sign-in failing to find the region when the RDS host was typed in capitals. ([#3689](https://github.com/TableProApp/TablePro/pull/3689))
- Verify Identity through an SSH tunnel on iPhone and iPad failing for PostgreSQL and Redis. ([#3689](https://github.com/TableProApp/TablePro/pull/3689))
- Autocomplete offering nothing after an apostrophe in a comment, a backslash in a string, or inside a quoted table name. ([#3690](https://github.com/TableProApp/TablePro/pull/3690))
- Autocomplete taking SET for a table alias in UPDATE statements. ([#3690](https://github.com/TableProApp/TablePro/pull/3690))
- A table created or dropped in the query editor on iPhone and iPad stayed out of, or in, the table list. ([#3697](https://github.com/TableProApp/TablePro/pull/3697))
- A dropped SSH tunnel on iPhone and iPad stayed broken until the next query failed. ([#3697](https://github.com/TableProApp/TablePro/pull/3697))
- MySQL and Oracle Truncate and Drop on iPhone and iPad did not say they commit the open transaction. ([#3697](https://github.com/TableProApp/TablePro/pull/3697))
- MySQL and MariaDB connections set to Verify CA failing when the certificate names a different host. ([#3697](https://github.com/TableProApp/TablePro/pull/3697))
- Closing an SSH tunnel on the Mac could write into another connection that had just reused its socket. ([#3697](https://github.com/TableProApp/TablePro/pull/3697))
- Cancelling one ClickHouse request could stop another request on the same connection. ([#3697](https://github.com/TableProApp/TablePro/pull/3697))
- Oracle connections set to Verify Identity and saved by host name failed through an SSH tunnel on iPhone and iPad. ([#3697](https://github.com/TableProApp/TablePro/pull/3697))
- An SSH agent whose keys ran out the server's sign-in attempts on the Mac did not say the server closed the connection. ([#3697](https://github.com/TableProApp/TablePro/pull/3697))
- On iPhone and iPad, query suggestions could change what SELECT ROW_COUNT() and SHOW WARNINGS reported. ([#3697](https://github.com/TableProApp/TablePro/pull/3697))
- An SSH second factor failed on iPhone and iPad when the server allowed a single sign-in attempt. ([#3697](https://github.com/TableProApp/TablePro/pull/3697))
- SQL Server's @@ROWCOUNT read 1 after every statement because of the transaction check. ([#3697](https://github.com/TableProApp/TablePro/pull/3697))
- Turning SSH off on iPhone or iPad left a tunnel that uses a Mac SSH profile on, on the Mac. ([#3697](https://github.com/TableProApp/TablePro/pull/3697))
- Filters and keys on PostgreSQL bit, boolean and real columns, DuckDB BIT and MySQL BIT found no row or failed. ([#3697](https://github.com/TableProApp/TablePro/pull/3697))
- Turning SSH off on iPhone or iPad erased the Mac's tunnel settings, and an imported tunnel stayed off on the Mac. ([#3697](https://github.com/TableProApp/TablePro/pull/3697))
- A Redis key holding a NUL byte listed and opened under a shorter name on iPhone and iPad. ([#3697](https://github.com/TableProApp/TablePro/pull/3697))
- The Structure editor merged two SQLite foreign keys when a declared name matched another key's generated name. ([#3697](https://github.com/TableProApp/TablePro/pull/3697))
- On iPhone and iPad, saving or deleting a connection did not warn that it drops the open transaction. ([#3697](https://github.com/TableProApp/TablePro/pull/3697))
- Redis escapes and a trailing backslash read differently on iPhone and iPad than on the Mac and in redis-cli. ([#3697](https://github.com/TableProApp/TablePro/pull/3697))
- The iPhone and iPad import sheet offered a MySQL connection that dials a Mac socket as if it could open. ([#3697](https://github.com/TableProApp/TablePro/pull/3697))
- Match localnetwork, tagged, command, sessiontype and version blocks in ~/.ssh/config applied whatever their condition. ([#3697](https://github.com/TableProApp/TablePro/pull/3697))
- The iPhone and iPad Structure screen showed each column of a composite foreign key as its own key. ([#3697](https://github.com/TableProApp/TablePro/pull/3697))
- On MySQL with autocommit off, a Structure or foreign key read on iPhone and iPad opened a transaction the bar missed. ([#3697](https://github.com/TableProApp/TablePro/pull/3697))
- ClickHouse edits stored NULL as empty text and failed on a column name holding a question mark. ([#3697](https://github.com/TableProApp/TablePro/pull/3697))
- Redis lines without a semicolon ran as one command on the Mac. ([#3697](https://github.com/TableProApp/TablePro/pull/3697))
- The Quick Connect widget listed connections that only a Mac can open. ([#3697](https://github.com/TableProApp/TablePro/pull/3697))
- ProxyJump none, ssh:// hops, IdentityAgent none and IdentityAgent SSH_AUTH_SOCK were read as host and socket names. ([#3697](https://github.com/TableProApp/TablePro/pull/3697))
- An Oracle PL/SQL block that ran DDL left its transaction shown as open. ([#3697](https://github.com/TableProApp/TablePro/pull/3697))
- On iPhone and iPad, a tunnel using a Mac SSH profile found no password and could keep the profile's old server. ([#3697](https://github.com/TableProApp/TablePro/pull/3697))
- A SQLite key or filter in a column with no type missed rows that stored the number as a number. ([#3697](https://github.com/TableProApp/TablePro/pull/3697))
- A Redis connection kept on another database on the Mac browsed database 0 on iPhone and iPad. ([#3697](https://github.com/TableProApp/TablePro/pull/3697))
- Adding a Redis hash row from JSON stored true as 1 and nested values as debug text. ([#3697](https://github.com/TableProApp/TablePro/pull/3697))
- SQLite foreign keys to a table with a non-ASCII name pointed at the child's own column. ([#3697](https://github.com/TableProApp/TablePro/pull/3697))
- Messages from plugins and some screens stayed in English on iPhone and iPad. ([#3697](https://github.com/TableProApp/TablePro/pull/3697))
- A typed ROLLBACK on iPhone and iPad left the grid, table list and row screen showing the undone changes. ([#3697](https://github.com/TableProApp/TablePro/pull/3697))
- Autocomplete in a long script opened inside comments and strings, went silent after them, or stalled typing. ([#3697](https://github.com/TableProApp/TablePro/pull/3697))
- An SSL Required set on iPhone or iPad stayed Preferred in iCloud, and an iCloud reset could flip Preferred to Required. ([#3697](https://github.com/TableProApp/TablePro/pull/3697))
- A Redis key with a non-breaking space or bytes that are not UTF-8 was deleted under another name on the Mac. ([#3697](https://github.com/TableProApp/TablePro/pull/3697))
- A jump host with no username failed as a rejected key instead of naming the missing username. ([#3697](https://github.com/TableProApp/TablePro/pull/3697))
- Opening a connection in one iPad window while another reconnected it showed a connection error. ([#3697](https://github.com/TableProApp/TablePro/pull/3697))
- Text filters on uuid, number or enum columns failed on DuckDB, and on PostgreSQL on iPhone and iPad. ([#3697](https://github.com/TableProApp/TablePro/pull/3697))
- A jump host with its own ProxyJump in ~/.ssh/config signed in with another hop's method. ([#3697](https://github.com/TableProApp/TablePro/pull/3697))
- The JSON editor's Save accepted leading zeros, unknown escapes and raw tabs. ([#3697](https://github.com/TableProApp/TablePro/pull/3697))
- Importing a connection on iPhone or iPad warned about SSH jump host key files the device never reads. ([#3697](https://github.com/TableProApp/TablePro/pull/3697))
- Cloudflare D1 and libSQL dropped foreign keys written as REFERENCES with no column. ([#3697](https://github.com/TableProApp/TablePro/pull/3697))
- PostgreSQL and DuckDB bit columns showed as booleans and filtered with TRUE or FALSE. ([#3697](https://github.com/TableProApp/TablePro/pull/3697))
- On iPhone and iPad, a tunnel the Mac forwards to a unix socket went to the database host and port instead. ([#3697](https://github.com/TableProApp/TablePro/pull/3697))
- Copy as JSON wrote invalid JSON for a JSON column holding a trailing comma or a byte order mark. ([#3697](https://github.com/TableProApp/TablePro/pull/3697))
- The Redis Type filter browsed another set of keys than Count Exactly counted. ([#3697](https://github.com/TableProApp/TablePro/pull/3697))
- SQLite tables whose names start with sqlite, such as sqlitebrowser_backup, were hidden. ([#3697](https://github.com/TableProApp/TablePro/pull/3697))
- On iPhone and iPad, a MySQL statement run while a table page loaded failed with Commands out of sync. ([#3697](https://github.com/TableProApp/TablePro/pull/3697))
- Mac connections with SSL read as SSL off on iPhone and iPad, and their exports left SSL out. ([#3697](https://github.com/TableProApp/TablePro/pull/3697))
- Replaying a Redis delete could remove another key when the key held a semicolon or an invisible space. ([#3697](https://github.com/TableProApp/TablePro/pull/3697))
- CanonicalizeHostname yes renamed a host reached through a jump, and a ProxyJump list followed every hop's own jump. ([#3697](https://github.com/TableProApp/TablePro/pull/3697))
- A database switch in one iPad window left the other window on the old session. ([#3697](https://github.com/TableProApp/TablePro/pull/3697))
- A history entry, saved query or SELECT * template replaced the query editor's text on iPhone and iPad. ([#3697](https://github.com/TableProApp/TablePro/pull/3697))
- MySQL connections set to Disabled on iPhone and iPad still negotiating TLS when a client certificate was imported. ([#3697](https://github.com/TableProApp/TablePro/pull/3697))
- A security key's private key file on the Mac asked for a passphrase instead of saying it needs an SSH agent. ([#3697](https://github.com/TableProApp/TablePro/pull/3697))
- Sharing a Mac connection from iPhone or iPad dropped its agent socket, TOTP, remote file and profile password. ([#3697](https://github.com/TableProApp/TablePro/pull/3697))
- On iPhone and iPad, Commit, Roll Back or a suggestion during a table page load cut the page short and hid Next. ([#3697](https://github.com/TableProApp/TablePro/pull/3697))
- Many connections opening at once through one SSH tunnel could time out on the Mac. ([#3697](https://github.com/TableProApp/TablePro/pull/3697))
- An SSH profile's removed port or last jump host came back from other Macs, and a profile that failed to save was lost. ([#3697](https://github.com/TableProApp/TablePro/pull/3697))
- Accepting a quoted name with a space in it, such as [Order Details], replaced only its last word. ([#3697](https://github.com/TableProApp/TablePro/pull/3697))
- A closed connection could stall every other connection on the same SSH tunnel on the Mac. ([#3697](https://github.com/TableProApp/TablePro/pull/3697))
- Text typed just before leaving the query editor on iPhone and iPad was not saved. ([#3697](https://github.com/TableProApp/TablePro/pull/3697))
- The buttons under a failed connection cut off their titles, such as Manage Connections. ([#3699](https://github.com/TableProApp/TablePro/pull/3699))
- Saving an edit on SQL Server, Snowflake, Trino or Teradata from a result missing a key column could change other rows. ([#3700](https://github.com/TableProApp/TablePro/pull/3700))
- A DELETE led by WITH, or whose only WHERE sat in a subquery, ran without the dangerous query prompt. ([#3700](https://github.com/TableProApp/TablePro/pull/3700))
- Reopen Last Session forgot a session whose connections had all failed or were not connected. ([#3701](https://github.com/TableProApp/TablePro/pull/3701))
- MCP tools that open a connection or a table timed out on a connection whose window showed it failed or not connected. ([#3701](https://github.com/TableProApp/TablePro/pull/3701))
- Reopen Last Session dropped connections that were on the connections strip but not connected. ([#3701](https://github.com/TableProApp/TablePro/pull/3701))
- SQL Server foreign keys showed NO ACTION for every ON DELETE and ON UPDATE rule. ([#3703](https://github.com/TableProApp/TablePro/pull/3703))
- An XLSX export turned a Windows line break inside a value into a plain line feed. ([#3707](https://github.com/TableProApp/TablePro/pull/3707))
- A JSON export wrote text such as TRUE in a text column as a JSON boolean, which imported back as true. ([#3707](https://github.com/TableProApp/TablePro/pull/3707))
- A CSV export wrote negative numbers such as -5 as '-5, so the file did not import back into a numeric column. ([#3707](https://github.com/TableProApp/TablePro/pull/3707))
- SQL Server showed a date with a midnight time, and a time with the date 1900-01-01. ([#3710](https://github.com/TableProApp/TablePro/pull/3710))
- A SQL Server SQL export restored text outside the database code page as question marks. ([#3710](https://github.com/TableProApp/TablePro/pull/3710))
- A DuckDB SQL export restored binary values as different bytes. ([#3710](https://github.com/TableProApp/TablePro/pull/3710))
- ClickHouse dropped the backslash before a quote inside an Array, Map or Tuple value, and saving that row failed. ([#3710](https://github.com/TableProApp/TablePro/pull/3710))
- Saving a ClickHouse row that held a backslash, tab or newline changed the value or failed. ([#3710](https://github.com/TableProApp/TablePro/pull/3710))
- SET and an INSERT column list offered columns of a joined or selected table instead of the table being written. ([#3713](https://github.com/TableProApp/TablePro/pull/3713))
- Pre-connect scripts could not find Homebrew tools when TablePro was opened from the Dock. ([#3715](https://github.com/TableProApp/TablePro/pull/3715))
- Canceling a connect left its pre-connect script running until it timed out. ([#3715](https://github.com/TableProApp/TablePro/pull/3715))
- The result footer left out each statement's own driver message after running several statements. ([#3716](https://github.com/TableProApp/TablePro/pull/3716))
- Writes to Amazon Keyspaces failed because every statement ran at the LOCAL_ONE consistency level. ([#3716](https://github.com/TableProApp/TablePro/pull/3716))
- Pasting into many cells of a data file rebuilt the page once for every cell. ([#3717](https://github.com/TableProApp/TablePro/pull/3717))
- Data file cleanup commands changed the cells between separately selected cells, not only the selected ones. ([#3717](https://github.com/TableProApp/TablePro/pull/3717))
- Cancelling the confirmation of Refresh Materialized View or Edit Comment showed it as an error. ([#3719](https://github.com/TableProApp/TablePro/pull/3719))
- A Cassandra function argument whose name starts or ends with a space or a quote lost it in the definition. ([#3719](https://github.com/TableProApp/TablePro/pull/3719))
- A PostgreSQL sequence in an SQL export restored as bigint with cache 1 instead of its own type and cache size. ([#3722](https://github.com/TableProApp/TablePro/pull/3722))
- Autocomplete inserts a mixed-case or reserved table or column name bare on PostgreSQL, Oracle and Snowflake. ([#3731](https://github.com/TableProApp/TablePro/pull/3731))
- SQL Server names, and Oracle schema and type names, with a bracket or quote before an accent mark were cut short. ([#3733](https://github.com/TableProApp/TablePro/pull/3733))
- Users & Roles no longer commits a transaction left open on a MySQL connection when it applies changes. ([#3733](https://github.com/TableProApp/TablePro/pull/3733))
- A SQL export with Structure only counted the rows of every table before it started. ([#3735](https://github.com/TableProApp/TablePro/pull/3735))
- Filters that ignore case failed on Trino and Presto with a REGEXP_LIKE error. ([#3737](https://github.com/TableProApp/TablePro/pull/3737))
- The cell Filter menu offered equals on a SQL Server TEXT column, which the server refuses. ([#3737](https://github.com/TableProApp/TablePro/pull/3737))
- The key, link and junction table icons in the ER diagram and its PNG export were drawn upside down. ([#3738](https://github.com/TableProApp/TablePro/pull/3738))
- The Compare & Sync Rows tab showed a DATE beside a TIMESTAMP as the same value, hiding the time that differed. ([#3739](https://github.com/TableProApp/TablePro/pull/3739))
- In the Compare & Sync Rows tab, copying a row did nothing and clicking a heading offered a sort that did nothing. ([#3739](https://github.com/TableProApp/TablePro/pull/3739))
- Format Query broke function arguments, FOR UPDATE and CREATE TABLE columns across lines, and ran EXPLAIN into SELECT. ([#3740](https://github.com/TableProApp/TablePro/pull/3740))
- A linked file added with git add --intent-to-add showed M and offered a history it does not have. ([#3751](https://github.com/TableProApp/TablePro/pull/3751))
- Show History showed earlier versions of a UTF-16 file without a byte order mark as garbled text. ([#3751](https://github.com/TableProApp/TablePro/pull/3751))
- SQL Server Windows Authentication through an SSH tunnel asked for a ticket to 127.0.0.1 instead of the server. ([#3754](https://github.com/TableProApp/TablePro/pull/3754))
- With Windows line endings, Left, Right and Delete in the SQL editor stopped between the two line-ending characters. ([#3756](https://github.com/TableProApp/TablePro/pull/3756))
- Ctrl+F, Ctrl+B, Ctrl+T, Ctrl+O and Option+Escape did nothing in the SQL editor. ([#3756](https://github.com/TableProApp/TablePro/pull/3756))
- Ctrl+Y after a Backspace pasted the deleted character instead of the last Ctrl+K kill. ([#3756](https://github.com/TableProApp/TablePro/pull/3756))
- In the SQL editor, Ctrl+K at a line end did not join lines, and a second Ctrl+A or Ctrl+E moved to another line. ([#3756](https://github.com/TableProApp/TablePro/pull/3756))
- The PHP serialized viewer could not open a value holding a PHP 8.1 enum case. ([#3761](https://github.com/TableProApp/TablePro/pull/3761))
- The ER diagram drew no edge for a SQLite foreign key that spelled its table in another case. ([#3763](https://github.com/TableProApp/TablePro/pull/3763))
- The ER diagram drew a foreign key into another schema to a same-named table of the current one. ([#3763](https://github.com/TableProApp/TablePro/pull/3763))
- The theme editor preview kept the old font size after the editor or data grid font changed. ([#3770](https://github.com/TableProApp/TablePro/pull/3770))
- Large Data Grid font sizes were cut off at the top and bottom of each row. ([#3770](https://github.com/TableProApp/TablePro/pull/3770))
- A MongoDB host list holding IPv6 addresses failed to connect. ([#3771](https://github.com/TableProApp/TablePro/pull/3771))
- Saving a MongoDB row could change another document when an ObjectId and a string _id read the same. ([#3771](https://github.com/TableProApp/TablePro/pull/3771))
- Saving a MongoDB row after an aggregation on its collection could change no document, or another one. ([#3771](https://github.com/TableProApp/TablePro/pull/3771))
- A MongoDB client key chosen in its own file was never loaded, so certificate sign-in failed. ([#3771](https://github.com/TableProApp/TablePro/pull/3771))
- MongoDB dates showed without their milliseconds, so saving a row keyed by a date could change another document. ([#3771](https://github.com/TableProApp/TablePro/pull/3771))
- MongoDB X.509 and AWS IAM sign-in failed when Auth Database was left empty. ([#3771](https://github.com/TableProApp/TablePro/pull/3771))
- Editing a connection, saved query or most settings on two devices before they synced undid the other device's change. ([#3773](https://github.com/TableProApp/TablePro/pull/3773))
- Delete existing rows before an import or a copy failed on ClickHouse, BigQuery and Spanner. ([#3778](https://github.com/TableProApp/TablePro/pull/3778))
- A data sync into a ClickHouse table failed on every updated row, and on deleted rows of a table with projections. ([#3778](https://github.com/TableProApp/TablePro/pull/3778))
- Copy as UPDATE Statement(s) on a ClickHouse table wrote a statement ClickHouse refuses. ([#3778](https://github.com/TableProApp/TablePro/pull/3778))
- A missing SSH key file asked for a passphrase instead of saying the file was not there. ([#3779](https://github.com/TableProApp/TablePro/pull/3779))
- ClickHouse queries with parameters failed when a comment held an apostrophe or a question mark. ([#3781](https://github.com/TableProApp/TablePro/pull/3781))
- Data sync to ClickHouse turned backslashes in text into escapes, so `C:\new` arrived with a newline. ([#3781](https://github.com/TableProApp/TablePro/pull/3781))
- ClickHouse refused to save text over 128 KiB and failed the first batch of a large import. ([#3781](https://github.com/TableProApp/TablePro/pull/3781))
- ClickHouse stored a plus sign in saved, imported or copied text as a space. ([#3781](https://github.com/TableProApp/TablePro/pull/3781))
- Search All Rows on a MongoDB collection skipped numbers, dates and ObjectIds. ([#3786](https://github.com/TableProApp/TablePro/pull/3786))
- A query tab saved by an old version could save edits to MongoDB aggregation rows into the wrong documents. ([#3786](https://github.com/TableProApp/TablePro/pull/3786))
- A filtered MongoDB table could show a row total that did not match its rows. ([#3786](https://github.com/TableProApp/TablePro/pull/3786))
- MongoDB backup and restore failed with X.509 or AWS sign-in, a bare IPv6 host, or extra TLS options. ([#3786](https://github.com/TableProApp/TablePro/pull/3786))
- Copy Connection String dropped a MongoDB connection's SRV setting and options, and a `+` in a pasted URL became a space. ([#3786](https://github.com/TableProApp/TablePro/pull/3786))
- A MongoDB option holding `&`, such as a CA file path or replica set name, broke or changed the connection. ([#3786](https://github.com/TableProApp/TablePro/pull/3786))
- Deleting a row in a ClickHouse table deleted every row sharing its sorting key, and editing a cell failed. ([#3787](https://github.com/TableProApp/TablePro/pull/3787))
- Editing or deleting one of two identical rows on Trino changed both. ([#3787](https://github.com/TableProApp/TablePro/pull/3787))
- Copy as UPDATE Statement(s) on a ClickHouse table matched every row sharing the sorting key. ([#3787](https://github.com/TableProApp/TablePro/pull/3787))
- Open Quickly lost an arrow key pressed right after typing. ([#3789](https://github.com/TableProApp/TablePro/pull/3789))
- Open Quickly paused on every keystroke when searching tables across several large connections. ([#3789](https://github.com/TableProApp/TablePro/pull/3789))
- Open Quickly did not highlight the selected row after typing a search, or highlighted two rows at once. ([#3789](https://github.com/TableProApp/TablePro/pull/3789))
- Clicking an autocomplete suggestion highlighted it a third of a second late. ([#3789](https://github.com/TableProApp/TablePro/pull/3789))
- Open Quickly and Jump to Column could leave the selected row or its section header scrolled out of view. ([#3789](https://github.com/TableProApp/TablePro/pull/3789))
- An idle MySQL connection could be released, dropping a temporary table or lock created behind a version comment. ([#3791](https://github.com/TableProApp/TablePro/pull/3791))
- Importing a MySQL dump failed on a version comment holding a quoted `*/` or on mysqldump's `DELIMITER ;;` line. ([#3791](https://github.com/TableProApp/TablePro/pull/3791))

### Security

- MySQL Verify CA and Verify Identity behind an SSH tunnel on iPhone and iPad accepting a certificate they should refuse. ([#3697](https://github.com/TableProApp/TablePro/pull/3697))
- MySQL and MariaDB connections set to Required sending the password or IAM token in plain text when TLS was stripped. ([#3697](https://github.com/TableProApp/TablePro/pull/3697))
- MCP clients creating a database, running maintenance or stopping a server session without asking at Safe Mode Silent. ([#3704](https://github.com/TableProApp/TablePro/pull/3704))
- A Windows line break inside a value split its CSV row, which let a formula after the break past sanitizing. ([#3707](https://github.com/TableProApp/TablePro/pull/3707))
- MySQL and MariaDB connections without TLS sent the password in plain text to a server that asked for it as typed. ([#3734](https://github.com/TableProApp/TablePro/pull/3734))
- MySQL and MariaDB connections set to Preferred sent the password in plain text to a server without TLS. ([#3734](https://github.com/TableProApp/TablePro/pull/3734))
- A Cloud SQL Auth Proxy connection sent its sign-in to another program already listening on its Local Port. ([#3734](https://github.com/TableProApp/TablePro/pull/3734))
- MySQL backup and restore through MariaDB's tools sending the password in plain text to a server without TLS. ([#3742](https://github.com/TableProApp/TablePro/pull/3742))
- A MongoDB SRV connection through a tunnel bypassed the tunnel and did not check the server certificate. ([#3771](https://github.com/TableProApp/TablePro/pull/3771))
- A quote followed by a combining accent could end a text value early in data sync and on Trino. ([#3781](https://github.com/TableProApp/TablePro/pull/3781))
- An option in an imported or opened MongoDB URL could turn off the certificate check the SSL mode asked for. ([#3786](https://github.com/TableProApp/TablePro/pull/3786))
- Safe Mode, MCP and AI chat could run a MySQL, MariaDB or TiDB statement hidden in a version comment without asking. ([#3791](https://github.com/TableProApp/TablePro/pull/3791))


## [0.82.2](https://github.com/TableProApp/TablePro/releases/tag/v0.82.2) - 2026-10-23 [CRITICAL]

### Changed

- The grid no longer edits or deletes ClickHouse, Snowflake, Trino or keyless Dameng rows; use a SQL statement instead. ([#3794](https://github.com/TableProApp/TablePro/pull/3794))

### Fixed

- A grid edit or delete on ClickHouse, Snowflake, Trino or a keyless Dameng table could change other rows too. ([#3794](https://github.com/TableProApp/TablePro/pull/3794))

### Security

- SAP HANA connections accepting a server certificate issued through a compromised intermediate CA (GO-2026-6809). ([#3796](https://github.com/TableProApp/TablePro/pull/3796))


## [0.82.0](https://github.com/TableProApp/TablePro/releases/tag/v0.82.0) - 2026-10-19

Solarized, GitHub, Catppuccin, Gruvbox, Tokyo Night and One Dark themes, VS Code theme import, and a Theme Editor with live preview.
Custom themes sync over iCloud. Appearance is set per Mac, and a Mac on an older version that syncs settings switches to System.
Set Value generates UUIDs and applies to every selected cell. Add Row, Duplicate Row and Paste fill a UUID primary key with no default.
Queries run on ClickHouse 23.8.0 to 23.8.8, read-only profiles connect, and servers before 22.3 load indexes, views and functions.
Get beta updates in Settings > General. Registry plugins update after a TablePro update instead of from an Update button.
SAP HANA plugin 1.0.0 to 1.0.3 shipped a helper without the Go crypto/tls fix for GO-2026-6607. It updates with TablePro.

### Added

- New UUID in a UUID primary key the server does not fill, on Add Row, Duplicate Row and Paste. ([#3446](https://github.com/TableProApp/TablePro/pull/3446))
- Edit > Set Value in the menu bar, with rows in Settings > Keyboard. ([#3446](https://github.com/TableProApp/TablePro/pull/3446))
- Generate UUID and Generate UUIDv7 in Set Value, the row inspector and Fill Column, a new value for each cell. ([#3446](https://github.com/TableProApp/TablePro/pull/3446))
- VS Code color theme import in Settings > Appearance, from the theme's `.json` file. ([#3452](https://github.com/TableProApp/TablePro/pull/3452))
- Theme Editor window with a live preview, undo and Revert Changes. Open windows show each edit as you make it. ([#3452](https://github.com/TableProApp/TablePro/pull/3452))
- iCloud sync of custom themes, with Settings on in Settings > Sync. ([#3452](https://github.com/TableProApp/TablePro/pull/3452))
- Theme import by dropping files on the Themes list, and export by dragging a theme to Finder. ([#3452](https://github.com/TableProApp/TablePro/pull/3452))
- Solarized, GitHub, Catppuccin, Gruvbox and Tokyo Night themes in light and dark, plus One Dark and One Light. ([#3452](https://github.com/TableProApp/TablePro/pull/3452))
- Get beta updates in Settings > General. Every update now comes from a signed feed at updates.tablepro.app. ([#3501](https://github.com/TableProApp/TablePro/pull/3501))
- Drag the line beside the connections strip to widen it and read long connection and database names. ([#3526](https://github.com/TableProApp/TablePro/pull/3526))

### Changed

- Set Value applies to every selected cell, or to the clicked column across the selected rows. ([#3446](https://github.com/TableProApp/TablePro/pull/3446))
- Text typed into a column that is not a date or time saved as typed, even when it reads like `now()`. ([#3446](https://github.com/TableProApp/TablePro/pull/3446))
- Set NULL and Set DEFAULT in the row inspector shown only where the column takes them, as in the data grid. ([#3446](https://github.com/TableProApp/TablePro/pull/3446))
- Default only on new rows on SQLite, libSQL, Turso, D1, ClickHouse, Databend, Snowflake, Trino, Cassandra and ScyllaDB. ([#3446](https://github.com/TableProApp/TablePro/pull/3446))
- SQL functions in Set Value and the row inspector listed per database and only where they fit the column. ([#3446](https://github.com/TableProApp/TablePro/pull/3446))
- UUID functions in SQL Functions replaced by Generate UUID, which writes the value itself. ([#3446](https://github.com/TableProApp/TablePro/pull/3446))
- Pending SQL functions in the data grid drawn like a pending default. ([#3446](https://github.com/TableProApp/TablePro/pull/3446))
- Server Dashboard sessions and slow queries shown as data grids, with Cancel Query and Terminate Session in the header. ([#3452](https://github.com/TableProApp/TablePro/pull/3452))
- Appearance (System, Light or Dark) kept per Mac instead of syncing. Older versions that sync settings switch to System. ([#3452](https://github.com/TableProApp/TablePro/pull/3452))
- SQL previews in history, filters, maintenance and review sheets highlighted as in the editor, in the editor font. ([#3452](https://github.com/TableProApp/TablePro/pull/3452))
- SQL aliases and parameters drawn in the editor text color instead of the NULL color. ([#3452](https://github.com/TableProApp/TablePro/pull/3452))
- Compare & Sync status bar shows the target connection's icon instead of a colored dot. ([#3452](https://github.com/TableProApp/TablePro/pull/3452))
- Terminate Session and Cancel Query confirmations name the session's process ID and user. ([#3452](https://github.com/TableProApp/TablePro/pull/3452))
- Data Files, Compare & Sync and Open in Window value windows show the theme in the titlebar on macOS 26 and later. ([#3452](https://github.com/TableProApp/TablePro/pull/3452))
- Editor tab strip over a themed window on macOS 26 and later drawn in a system fill instead of the theme color. ([#3452](https://github.com/TableProApp/TablePro/pull/3452))
- Themes move to the Trash instead of being deleted. Undo reverts a trash, rename, duplicate or import. ([#3452](https://github.com/TableProApp/TablePro/pull/3452))
- Plugin download progress shown as the bytes arrive instead of jumping to full at the end. ([#3491](https://github.com/TableProApp/TablePro/pull/3491))
- Welcome window and What's New show the build number after the version. ([#3497](https://github.com/TableProApp/TablePro/pull/3497))
- Registry drivers such as Oracle, SQL Server and MongoDB load on first use instead of at launch. ([#3502](https://github.com/TableProApp/TablePro/pull/3502))
- Registry plugins update after a TablePro update, not from an Update button; a loaded one updates at the next launch. ([#3507](https://github.com/TableProApp/TablePro/pull/3507))

### Removed

- The `com.TablePro.customRegistryURL` setting for a custom plugin registry. ([#3515](https://github.com/TableProApp/TablePro/pull/3515))

### Fixed

- Every ClickHouse query after connecting failing with `UNKNOWN_SETTING` on 23.8.0 to 23.8.8. ([#3445](https://github.com/TableProApp/TablePro/pull/3445))
- SQL Server 2016 RTM offered a `CREATE OR ALTER VIEW` template it cannot run, and Azure SQL a drop-and-create one. ([#3445](https://github.com/TableProApp/TablePro/pull/3445))
- ClickHouse SQL export writing the current database's table structure for a table in another database. ([#3445](https://github.com/TableProApp/TablePro/pull/3445))
- ClickHouse users with a read-only profile unable to connect. ([#3445](https://github.com/TableProApp/TablePro/pull/3445))
- ClickHouse indexes, view definitions, functions, table comments and sizes failing to load on servers before 22.3. ([#3445](https://github.com/TableProApp/TablePro/pull/3445))
- Opening a ClickHouse executable function's definition showing a syntax error. ([#3445](https://github.com/TableProApp/TablePro/pull/3445))
- A ClickHouse query that failed partway showing its partial rows and the error text as a row instead of the error. ([#3445](https://github.com/TableProApp/TablePro/pull/3445))
- A ClickHouse query with a `FORMAT` clause showing garbled rows in the grid and in an export. ([#3445](https://github.com/TableProApp/TablePro/pull/3445))
- Stored text such as `CURRENT_DATE` turning into today's date on Duplicate Row or Restore Previous Values. ([#3446](https://github.com/TableProApp/TablePro/pull/3446))
- MariaDB `uuid` columns read as `CHAR`. ([#3446](https://github.com/TableProApp/TablePro/pull/3446))
- SQLite's `datetime('now')` offered on DuckDB and `gen_random_uuid()` on Redshift. ([#3446](https://github.com/TableProApp/TablePro/pull/3446))
- Empty field in the multi-row inspector after the selected rows were given different values. ([#3446](https://github.com/TableProApp/TablePro/pull/3446))
- `NOW()` offered on SQLite, Oracle, Cassandra and MongoDB, where it fails or saves the text. ([#3446](https://github.com/TableProApp/TablePro/pull/3446))
- Default on a saved row storing the text `__DEFAULT__` on Teradata and DynamoDB. ([#3446](https://github.com/TableProApp/TablePro/pull/3446))
- Copy as INSERT and Copy as UPDATE quoting a staged SQL function. ([#3446](https://github.com/TableProApp/TablePro/pull/3446))
- SQL functions saved as text on SQL Server, Teradata, Spanner and BigQuery. ([#3446](https://github.com/TableProApp/TablePro/pull/3446))
- SQL Functions such as SQLite's `datetime('now')` and ClickHouse's `today()` saved as quoted text. ([#3446](https://github.com/TableProApp/TablePro/pull/3446))
- Date functions and a date picker offered on Cassandra and ScyllaDB `timeuuid` columns. ([#3446](https://github.com/TableProApp/TablePro/pull/3446))
- Translucent theme selection, as in Dracula and Nord, in a different shade on rows, row numbers and column headers. ([#3452](https://github.com/TableProApp/TablePro/pull/3452))
- Theme editor bringing back a theme file deleted in Finder on the next change. ([#3452](https://github.com/TableProApp/TablePro/pull/3452))
- Inline cell editor, the array editor's Edit as Text, and the inspector's hex dump and map pane ignoring the theme. ([#3452](https://github.com/TableProApp/TablePro/pull/3452))
- Edit as Text in the array editor turning straight quotes and dashes into curly quotes and long dashes. ([#3452](https://github.com/TableProApp/TablePro/pull/3452))
- Selected row text in white over a theme's selection color, or in the theme's color over the system selection. ([#3452](https://github.com/TableProApp/TablePro/pull/3452))
- Theme files with a JSON syntax error reported without the line and column. ([#3452](https://github.com/TableProApp/TablePro/pull/3452))
- Connecting and Not connected panes, and Agent mode, in the system window color under a theme before macOS 26. ([#3452](https://github.com/TableProApp/TablePro/pull/3452))
- Selected text in SQL previews, such as query history, ignoring the theme's selection color. ([#3452](https://github.com/TableProApp/TablePro/pull/3452))
- Changes to a theme file made outside TablePro not shown until Settings > Appearance was opened. ([#3452](https://github.com/TableProApp/TablePro/pull/3452))
- Server Dashboard lists and the Query Insights chart ignoring the theme. ([#3452](https://github.com/TableProApp/TablePro/pull/3452))
- No-match, invalid and NULL states in the JSON, PHP and array viewers drawn without the theme's background. ([#3452](https://github.com/TableProApp/TablePro/pull/3452))
- Agent result states and proposed SQL ignoring the theme. ([#3452](https://github.com/TableProApp/TablePro/pull/3452))
- Compare & Sync row states and Data Files loading and failure states drawn without the theme's grid background. ([#3452](https://github.com/TableProApp/TablePro/pull/3452))
- Shapes in the result Map view keeping the previous Accent color after it changes. ([#3452](https://github.com/TableProApp/TablePro/pull/3452))
- Structure and Create Table code placeholders, Startup SQL in a link and the tunnel command preview ignoring the theme. ([#3452](https://github.com/TableProApp/TablePro/pull/3452))
- System-colored alternate rows, header and booleans in a theme that sets only the grid background and text. ([#3452](https://github.com/TableProApp/TablePro/pull/3452))
- Bars in query, history, filter, structure, plan, compare and other panes drawing a system band over a themed window. ([#3452](https://github.com/TableProApp/TablePro/pull/3452))
- System header band on the data grid and the Query Plan and Users & Roles trees under a theme with header colors. ([#3452](https://github.com/TableProApp/TablePro/pull/3452))
- Two themes with the same name impossible to tell apart in the theme pickers. ([#3452](https://github.com/TableProApp/TablePro/pull/3452))
- No outline around a selected cell range in Dracula and Nord. ([#3452](https://github.com/TableProApp/TablePro/pull/3452))
- No warning on a connection in the Welcome window whose driver plugin failed to load or is out of date. ([#3478](https://github.com/TableProApp/TablePro/pull/3478))
- Snowflake, Kafka and GitHub Copilot saw every TablePro build as version 1.0.0. ([#3517](https://github.com/TableProApp/TablePro/pull/3517))
- Object browser squeezed below its minimum width after the connections strip slid in. ([#3526](https://github.com/TableProApp/TablePro/pull/3526))

### Security

- SAP HANA plugin 1.0.0 to 1.0.3 shipping a helper built with Go 1.27.1, without the crypto/tls fix for GO-2026-6607. ([#3513](https://github.com/TableProApp/TablePro/pull/3513))


## [0.81.0] - 2026-10-16

Cloud Firestore, Firebase Realtime Database and Google Cloud Bigtable connect through new registry plugins.
Each database in the connections strip keeps its own tabs, and Oracle query tabs get a schema picker.
Themes color every content view and the window background. Themes made for earlier versions need to be recreated.
Plugins signed by other developers stop loading, and HTML and XML export are removed.

### Added

- Header, grid line, selection and focus colors in the theme editor. (#2791)
- Light theme and Dark theme pickers in Settings > Appearance, plus New Theme Based On, Rename and Show in Finder. (#3395)
- Reason shown in Settings > Appearance for a theme file that could not be loaded. (#2791)
- Window background color in themes. On macOS 26 and later the sidebar, inspector and toolbar take it on. (#3406)
- Setting in Settings > General to hide the version and Check for Updates on the Welcome window. (#3353 by @RaffeYang)
- Install Parquet… in the Export dialog's format menu when the Parquet plugin is not installed. (#3380)
- Cloud Firestore and Firebase Realtime Database as a registry plugin over their REST APIs. (#2504, #3392 by @i87ce)
- Google Cloud Bigtable as a registry plugin over the REST API. (#3419 by @i87ce)
- Warning banner and Test Connection notice for a server warning at login, such as an Oracle password about to expire. (#3401, #3407)
- Schema picker in the query editor, on servers that switch schemas such as Oracle. (#3436)

### Changed

- Default Light and Default Dark use the system colors in the editor and data grid, and Xcode's default syntax colors. (#3395)
- Themes color every content view, including trees, diffs, diagrams and charts. Controls and Settings stay system. (#3406)
- JSON and PHP tree values use the editor's syntax colors, matching the same value shown as text. (#2791, #3406)
- Theme file format 3, with every color optional. Themes from earlier versions do not load and need to be recreated. (#3395)
- Triggers and ClickHouse Parts in table structure shown as data grids, with multiple selection and Copy. (#3406)
- Filter and maintenance previews highlighted in the editor font, as SQL or, for DynamoDB, as JSON. (#3408, #3409)
- Commas instead of dots between details in Quick Switcher, autocomplete, Settings, plans, tooltips and the result bar. (#3409)
- Settings > Editor grouped into Display, Gutter and Editing. (#2793)
- Editor Font and Data Grid Font moved to Settings > Editor and Settings > Data, and kept per Mac. (#2791)
- Editor font size range of 10 to 24 points everywhere, including zoom. (#2791)
- Pre-connect script and SQLite extension prompts close as Cancel after 60 seconds without an answer. (#3381)
- Connections with a pre-connect script wait for you to reconnect a dropped tunnel. (#3381)
- iCloud Sync watches the network and the iCloud account only while it is turned on. (#3376)
- tablepro command ships inside the app, linked from a Terminal line in Settings > General without an admin prompt. (#3372)
- MCP server runs only while Enable MCP Server is on in Settings > MCP, including for clients and pairing. (#3368)
- Edit > Data shown only in data file windows. (#3364)
- Smaller updates: 20 MB on Apple silicon and 23 MB on Intel, down from 32 MB and 35 MB. (#3363)
- PostgreSQL on iPhone and iPad commits several statements one at a time, keeping the ones before a failure. (#3399, #3404)
- MySQL dumps write TIMESTAMP values in UTC and turn off foreign key checks while they load, as mysqldump does. (#3427)
- AI chat code blocks show all their code in the editor font and colors, without line numbers. (#3432)
- AI chat shows its scroll bar as set in System Settings. (#3432)
- Set Value > Empty and Set EMPTY offered only on columns that can hold an empty value. (#3428)
- Clearing a date, number or boolean cell in a NOT NULL column keeps the stored value instead of saving an empty string. (#3428)
- Clearing a Redis key's TTL in the grid removes its expiry. (#3428)
- Each database in the connections strip keeps its own tabs. The tab bar shows the tabs of the one you are on. (#3431, #3436)
- Query tabs stay on the schema they were opened in on servers that switch schemas, instead of following the sidebar. (#3436)
- Close Tab with no tab left closes the database's entry in the connections strip, then the connection. (#3436)

### Removed

- Interface, Sidebar and Toolbar color groups, which had no effect, from the theme editor and the theme file. (#2791)
- Fonts from the theme file. (#2791)
- Clipboard URL banner in the New Connection form. Import from URL fills the form from a pasted link. (#3388)
- Share > Copy as JSON in the connection list. Copy as JSON in the data grid stays. (#3388)
- Export as SQL in the ER diagram. File > Export > Export Tables… to SQL with Structure writes the DDL. (#3384)
- Enum label editing and New Type… for PostgreSQL types. Run `ALTER TYPE` or `CREATE TYPE` in a query tab. (#3383)
- Server Dashboard for SQLite and DuckDB. (#3379)
- Dashboard button from Customize Toolbar. Open the Server Dashboard from the Database menu or Actions. (#3379)
- Loading plugins signed by other developers, and Trusted Plugin Developers in Settings > Plugins. (#3377)
- Browse tab and plugin download counts in Settings > Plugins. (#3377)
- On/off switch for each plugin in Settings > Plugins. (#3377)
- Theme install from the plugin registry. (#3377)
- HTML and XML export. (#3375)
- File > Server-Side Export… for Oracle, Snowflake and BigQuery. Run the unload statement in a query tab instead. (#3373)
- Cursor AI provider. A saved Cursor provider is dropped; Cursor still reaches TablePro through the MCP server. (#3361)
- Sign in with xAI. An xAI provider needs an xAI API key. (#3361)
- Per-kind toggles in Settings > Notifications. Kinds you turned off notify again while notifications are on. (#3386)
- Require authentication switch in Settings > MCP. Every MCP request needs a token, including one from this Mac. (#3371)

### Fixed

- Line Number color having no effect on the editor gutter. (#2791)
- Default Light used for the dark theme when the chosen dark theme could not be loaded. (#2791)
- Editor zoom lost on the next appearance or theme change. (#2791)
- DDL, trigger and SQL import previews keeping the previous theme's colors. (#2791)
- Query history preview ignoring the theme and the editor font. (#2791)
- Theme editor changing the active theme instead of the theme selected for the slot being edited. (#2791)
- Malformed theme files loading as Default Light under their own name. (#2791)
- Color with a typo in it rendering as a different color instead of being reported. (#2791)
- Editor and data grid colors not following a change to the Accent color, Highlight color or Increase Contrast. (#3395)
- Selected text in the editor ignoring the Highlight color, and the cursor ignoring the Accent color. (#3395)
- Zoom In and Zoom Out staying enabled at the largest and smallest font size. (#3395)
- Theme color wells and the theme preview unreadable to VoiceOver. (#2793)
- Query plan image export coming out light in Dark mode. (#3406)
- Favorite query field turning straight quotes into curly quotes. (#3406)
- One unreadable setting, or one unknown AI provider, resetting its whole settings group to defaults. (#3361)
- Reopen Last Session forgetting its connections after an MCP client launched TablePro in the background. (#3368)
- GitHub Copilot starting at launch when not in use, and running on after AI was turned off or Copilot was removed. (#3365)
- Settings > AI reading sign-in tokens and running command line tools for providers that were never added. (#3366)
- Database type icon and checkmark hard to see on the selected row in Choose a Database. (#3409)
- Oracle connection timing out after 30 seconds when the password is about to expire. (#3401, #3407)
- Oracle session left open on the server when a connect was canceled during login. (#3407)
- MySQL dumps failing to restore on zero dates such as `0000-00-00`, or renumbering an AUTO_INCREMENT value of 0. (#3414, #3427)
- Strings with backslashes changing when a MySQL dump is restored on a server using NO_BACKSLASH_ESCAPES. (#3427)
- TIMESTAMP values shifting when a MySQL dump or copy moves between servers in different time zones. (#3427)
- MySQL dumps exported from an ANSI_QUOTES session failing to restore. (#3427)
- Restored MySQL routines, triggers and events losing the SQL mode they were created with. (#3427)
- MySQL dumps failing in the mysql client when a table references one created after it. (#3427)
- PostgreSQL dumps changing dates, intervals and floats exported from a session with non-default output settings. (#3427)
- Imported SQL files changing settings on the editor's connection, such as an empty search_path after a pg_dump file. (#3427)
- MySQL Object Copy and Import from connection failing on zero dates and renumbering AUTO_INCREMENT values of 0. (#3427)
- SQL import reporting a rollback after MySQL had already committed the file's schema changes. (#3427)
- Clearing a date, number or boolean value saving an empty string instead of NULL, shown as `0000-00-00` on MySQL. (#3428, #3429)
- Pasting a copied NULL cell writing the text NULL instead of a NULL value. (#3428)
- Inspector's boolean picker showing false for a value set to NULL in the grid. (#3428)
- Clearing an Elasticsearch long, short or byte field sending an empty string the mapping refuses. (#3428)
- Empty line in pasted cells moving the values below it up a row, or cutting off the columns after it. (#3428)
- Only the first statement running on iPhone and iPad when the query holds several. (#3399, #3404)
- Query on iPhone and iPad showing nothing after CREATE, DROP, a write that changed no rows, or any Oracle write. (#3399, #3404)
- SQLite on iPhone and iPad reporting a row that broke a CHECK or UNIQUE constraint as saved. (#3399, #3404)
- Previous write's row count shown after a SQLite CREATE, DROP or ALTER. (#3399, #3404)
- SQLite, PostgreSQL, MySQL and DuckDB query on iPhone and iPad hiding an error raised after the first rows. (#3399, #3404)
- Stop on iPhone and iPad letting a SQLite or PostgreSQL statement commit, and restarting a DuckDB query. (#3399, #3404)
- Query run right after Stop on iPhone and iPad showing no rows. (#3399, #3404)
- PostgreSQL query on iPhone and iPad downloading the whole table before showing the first 10,000 rows. (#3399, #3404)
- DuckDB result on iPhone and iPad cut at 10,000 rows without the notice that more rows exist. (#3399, #3404)
- MySQL failing every query after a procedure that returns rows, and a procedure failing midway reported as success. (#3399, #3404)
- Redis command on iPhone and iPad reading a line break as part of a value, and dropping an empty quoted value. (#3399, #3404)
- View DDL shown as a made-up CREATE TABLE on SQL Server, Oracle, Dameng, DuckDB, Redshift and Cassandra. (#3402, #3405)
- Show DDL and Copy DDL failing on every view on SQLite, libSQL, Cloudflare D1, SAP HANA, Spanner, Trino and Teradata. (#3405)
- SQL Server view definitions showing the old name after a rename, and blank for an encrypted view or a dotted name. (#3405)
- SQL Server Edit View Definition template creating the view in the default schema instead of the view's own. (#3405)
- Oracle view DDL losing the view's column names, and cut off after 4000 bytes without saying so. (#3405)
- Trino materialized views left out of SQL exports. (#3405)
- Return in Switch Connection reopening the current connection after typing another connection's name. (#3415)
- AI chat stuttering while scrolling, and code blocks cutting off their last lines and catching the scroll. (#3432)
- AI chat showing code and notes indented under a list item outside the list, with extra indentation. (#3432)
- AI chat tables after a line of text, or without outer pipes, shown as plain text. (#3432)
- AI chat not following a reply as it streams, and jumping to the end after scrolling up. (#3432)
- Scroll to latest message button in AI chat never appearing. (#3432)
- AI reasoning text not updating while it streams. (#3432)
- Switching database from the toolbar, sidebar or Open Database leaving the previous database's tab on screen. (#3436)
- Quick Switcher marking a table as open when a table of the same name was open in another database. (#3436)
- Table Info in the inspector showing the numbers of a table of the same name in another database. (#3436)
- Links, AppleScript and MCP `open_table_tab` focusing a table of the same name in another database. (#3436)
- Dropped databases staying in the connections strip, where clicking them failed with an error. (#3436)
- A query tab moved to another database in its database picker keeping the old database's schema. (#3436)
- Connections strip missing a database whose tabs were in a torn-off window. (#3436)

### Security

- GitHub Copilot language server pinned to a reviewed version and checksum instead of the latest npm release. (#3365)
- Prompts from MCP clients, pairing and query links taking focus from other apps, and Return approving them. (#3370)
- Pre-connect scripts running unprompted for a connection opened by MCP, AppleScript, the AI assistant, Compare or Copy To. (#3381)
- Import and Transfer To writing rows without Safe Mode's confirmation, Touch ID or audit log entry. (#3387)

## [0.80.0] - 2026-10-11

Google Cloud IAM sign-in for MySQL and PostgreSQL on Cloud SQL, with no Cloud SQL Auth Proxy.
MySQL and MariaDB connect through a local Unix socket.
A geometry value opens on a map in the row inspector, and the status bar shows Sum, Average and Count of the selected cells.
Connections and groups take custom icons. Connection exports carry saved queries and open only in 0.80.0 or later.

### Added

- Google Cloud IAM sign-in for MySQL and PostgreSQL on Cloud SQL, without the Cloud SQL Auth Proxy. (#3297 by @i87ce)
- Row and text selection in the JSON and PHP viewer trees, with `Cmd+C` copying the selected values. (#3304)
- Clickable links for http, https and mailto values in the JSON and PHP viewer trees and the inspector's JSON tab. (#3304)
- Color swatches beside hex, `rgb()` and `hsl()` values in the JSON and PHP viewer trees and the inspector's JSON tab. (#3304)
- Map preview of a geometry value in the row inspector, with Text and Map segments, Fit to Geometry and Open in Window. (#3303)
- Sum, Average and Count of the selected cells in the status bar, with Minimum, Maximum and Copy in its popover. (#3306)
- Select Column in the column header menu. (#3306)
- Move Tab to Connection… (`Ctrl+Option+Cmd+C`) in the Database menu and the tab menu, for query tabs. (#3307)
- A + button at the foot of the sidebar for New Table, New View, New Schema, New Database and New Folder. (#3308, #3310)
- A + button at the foot of the Favorites sidebar for New Query, New Favorite, New Folder and Add Linked SQL Folder. (#3308, #3310)
- New Folder in the Database menu. (#3308, #3310)
- Comment field in Create Table. (#3308, #3310)
- Table comment in the Structure tab, saved with the other structure changes. (#3308, #3310)
- Edit Comment… for MySQL, MariaDB, ClickHouse, CockroachDB, Redshift, SQL Server, Oracle, DuckDB and others. (#3308, #3310)
- Custom icons for connections and groups on Mac and iPhone, picked from searchable symbols and synced through iCloud. (#3309, #3313)
- Edit Group… in the welcome window, with name, icon, color and parent group in one sheet. (#3309, #3313)
- Group, tags and color in the MCP connection list and on the AppleScript connection class. (#3326)
- Pairing links take `state` and `response_mode`, and send a standard `code` to any redirect. (#3325)
- A `connections:display` pairing scope, off by default, that lets a launcher list connections hidden from AI. (#3331)
- MySQL and MariaDB connections through a local Unix socket. (#3323)
- `socket` parameter in `mysql://` and `mariadb://` URLs and `tablepro://import` links. (#3330)
- `tablepro://settings` and `tablepro://settings/<pane>` links that open Settings on a pane. (#3322)
- Saved queries in connection exports, with their folders and keywords, and an option to add global saved queries. (#3327)
- Saved queries imported with connections from TablePro, TablePlus, Sequel Ace, DBeaver, DataGrip and Beekeeper Studio. (#3327)
- Help > Integrations, which opens the integrations directory on tablepro.app. (#3332)
- View > Filter Schemas… to choose the schemas listed in the sidebar, Open Quickly, export and the column type picker. (#3343)

### Changed

- Settings > MCP in place of Settings > Integrations, and MCP Activity… in place of TablePro > Integrations…. (#3324)
- Settings > Sync names what stops iCloud Sync, such as full iCloud storage, with the action that clears it. (#3299)
- Value filters stay through sorting, paging and the filter bar, and clear when the tab shows another table or query. (#3329)
- Save, Refresh and sorting keep the selected rows, matched by primary key. (#3329)
- Connection files keep the full path of nested groups, and import rebuilds that path. (#3327)
- Connection files written by this version, Team Catalog files included, open only in this version or later. (#3327)
- **Keep Existing, Add Queries** in place of **Skip** for a duplicate connection on import. (#3327)
- Importing connections asks before adding their startup SQL, the same way it asks about tunnel commands. (#3327)

### Deprecated

- Pairing links without `response_mode`, which wrap the code in `context` for `raycast://` redirects. (#3325)

### Fixed

- PostgreSQL slow to connect, browse, search, commit and switch schema on databases with many schemas. (#3343)
- Export dialog and column type picker slow to open on PostgreSQL databases with many schemas. (#3343)
- Database switcher slow to open on servers with many or large databases. (#3343)
- Table sizes read on every table switch while the inspector was closed. (#3343)
- Primary keys missing for PostgreSQL roles that can only read a table. (#3343)
- Materialized views and foreign tables listed in PostgreSQL schemas the role cannot read. (#3343)
- Table Info showing -1 rows for a PostgreSQL table that was never analyzed. (#3343)
- MCP database statistics reporting 0 tables for another PostgreSQL database, or failing when one refuses CONNECT. (#3343)
- Opening a PostgreSQL table on iPhone and iPad slow on databases with many tables. (#3343)
- Value filter cleared by Save, Refresh, Restore Previous Values and hiding a column. (#3316, #3329)
- Value filter lost on a background tab whose rows were freed, or by choosing the result already shown. (#3329)
- Save in a query tab running the statement at the caret instead of reading its result again, and losing the sort. (#3329)
- Sort arrow left on a query tab's columns after Run. (#3329)
- Header sort on rows returned by an `INSERT`, `UPDATE` or `DELETE` running that statement again. (#3329)
- Header sort on a pinned result, or on one of several results, dropping the other results. (#3329)
- New View… offered on Redis and other engines without views. (#3308, #3310)
- Column comments typed in Create Table dropped on PostgreSQL, SQL Server, Oracle, DuckDB and Teradata. (#3308, #3310)
- DuckDB Create Table failing on an auto-increment column. (#3308, #3310)
- Oracle Create Table ignoring Auto Increment. (#3308, #3310)
- DuckDB errors shown as "Unknown DuckDB error" instead of the message DuckDB returned. (#3308, #3310)
- Create Table and structure saves failing on Teradata when they run more than one statement. (#3308, #3310)
- BigQuery table comments showing partition, labels and timestamps instead of the description. (#3308, #3310)
- Teradata Table Info counting every row of the table each time it opened. (#3308, #3310)
- Create Table keeping a draft that could only fail again once the table existed and a later index or comment failed. (#3308, #3310)
- An AWS IAM sign-in to MySQL failing to reconnect after an idle release, and Stop failing, once its token expired. (#3297 by @i87ce)
- MySQL and MariaDB connections with SSL Disabled still using TLS when a client certificate or key was saved. (#3315)
- SQL Server empty strings and binaries shown as NULL, reverting edits on Save in a table without a primary key. (#3302, #3305)
- Saves to a SQL Server or Oracle table without a primary key reporting success when no row matched. (#3305)
- SQL Server `datetimeoffset` values shown, copied and exported without their offset. (#3305)
- SQL Server `geography`, `geometry` and `hierarchyid` values shown as NULL. (#3305)
- A possible crash when a result holds a SQL Server `sql_variant` value. (#3305)
- iCloud Sync errors shown as raw CloudKit text with record IDs, on Mac and iPhone. (#3299)
- Every pending change resent on each edit and app switch while iCloud storage is full or iCloud is signed out. (#3299)
- Synced and a new Last Synced time after a sync whose download failed. (#3299)
- A restricted or not yet ready iCloud account told to sign in. (#3299)
- Signing in to another iCloud account on a Mac reusing the previous account's sync state. (#3299)
- TablePro data deleted in iCloud settings uploaded again without asking. (#3299)
- Sync not resuming on its own when the network comes back. (#3299)
- iPhone and iPad downloading the same changes again on every sync while uploads failed. (#3299)
- Apply and Return in Filter Values… keeping every value after a search narrowed the list. (#3300)
- Return in Filter Values… hiding every row when no value was selected. (#3300)
- Clicks on the Select All label in Filter Values… doing nothing. (#3300)
- "Values from 1 loaded rows" in Filter Values…. (#3300)
- The connection form, Acknowledgements and MCP Activity sidebars dragged shut with no way to bring them back. (#3301)
- The Users & Roles list and the server dashboard's slow queries staying hidden for good once dragged shut. (#3301)
- A JSON cell edit made in the popover lost on Save after Open in Window. (#3304)
- Copy Value on a JSON object or array copying only the rows a tree filter left on screen. (#3304)
- The JSON tree filter matching array positions such as `[1]`, counts such as `{2 keys}` and the `…` row. (#3304)
- "JSON Too Large" in Tree mode for a minified value under the 100,000 character cap. (#3304)
- Shift-click or Cmd-click after clicking a cell selecting only the cell clicked last. (#3306)
- Cmd-click on a cell inside a selected block not deselecting it. (#3306)
- MySQL and MariaDB DECIMAL columns in results treated as text in charts, sorting and JSON copy. (#3306)
- Column Statistics showing very small values as 0 and rounding long integers. (#3306)
- Copying more than 50,000 rows of selected cells cutting the text without saying so. (#3306)
- Disclosure arrows in the inspector's JSON tab doing nothing under a filter, then collapsing rows once it was cleared. (#3304)
- Copy Key Path not quoting keys such as `a.b` and `content-type`, giving a wrong or unparseable path. (#3304)
- "Invalid JSON" in Tree mode for a NULL or empty JSON cell. (#3304)
- "{1 keys}" and "[1 items]" for a one-member object or array in the JSON and PHP viewer trees. (#3304)
- A broken character before the `…` of a long string in the JSON and PHP viewer trees. (#3304)
- Binary geometry values shown as garbled text in the row inspector, where typing replaced the bytes with text. (#3303)
- Binary values saved as text after Set NULL or Set DEFAULT was cleared in the row inspector. (#3303)
- Crash when a spatial or JSON column held a value with thousands of nested brackets. (#3303)
- Parts of a multi-part geometry missing from the map with nothing saying so. (#3303)
- Geographic SRIDs such as 4258, 4283 and 7844 refused by the map as projected coordinate systems. (#3303)
- GeoJSON with a lowercase type name such as `point` not drawn on the map. (#3303)
- A column holding only curved geometry losing the Map view, and `CIRCULARSTRINGM` called unreadable instead of named. (#3303)
- Closing the only tab of a connection first opened from a link or the query history deleting its saved tabs. (#3307)
- A reopened tab disappearing when its connection's saved tabs finished loading. (#3307)
- Picking a connection that was still connecting restarting its connect. (#3307)
- A `.sql` file opening on the connection that connected last instead of the one on screen. (#3307)
- Opening an already open `.sql` file, linked favorite, query link or database file not showing its connection and tab. (#3307)
- Picking a database in the query editor rerunning the statement at the caret, writes included, without asking. (#3307)
- "Connection Failed: Cancelled by user." after declining a connect prompt from Switch Connection. (#3307)
- A database link with a filter replacing the filters of a tab already showing that table. (#3314)
- A cleared group, tag, AI rule, startup command or SSH profile, or a group's old parent, returning after iCloud sync. (#3309, #3313)
- Exported connections taking the color of another group with the same name. (#3309, #3313)
- Copy TablePro Link dropping the connect and query timeouts, and new tags after the first. (#3309, #3313)
- The toolbar keeping a connection's old name after it was renamed while connected. (#3309, #3313)
- iOS widget icons differing from the app for Dameng, Snowflake, Beancount, SurrealDB and Kafka connections. (#3309, #3313)
- No icon for a connection to a database type no installed plugin describes. (#3309, #3313)
- MCP clients on the Mac locked out for 5 minutes after five requests sent without a token. (#3320)
- An expired MCP token answered as unknown, without the documented `-33008` code and `token expired` challenge. (#3339)
- A `%2B` in a pairing redirect's own query arriving at the callback as `+`. (#3325)
- Connections exported from iPhone, or with an SSL mode TablePro did not recognize, imported with SSL off. (#3327)
- Saving or importing connections while the connection library could not be read replacing every saved connection. (#3327)
- Import counting connections it could not save and storing their passwords in the Keychain. (#3327)
- Import creating the groups, tags and credential profiles of connections left unselected. (#3327)
- An unpredictable password when two imported rows replaced the same connection. (#3327)
- TablePlus import reading the default folder instead of the data location set in TablePlus. (#3327)

### Security

- Duplicating a connection set to Blocked for external access making the copy readable over MCP. (#3309, #3313)
- MCP completions offering a connection for up to 15 seconds after it was set to Never or Blocked. (#3347)
- Generated SQL quoting broken by a combining mark after a quote in DuckDB names and a backslash in ClickHouse names. (#3308, #3310)
- A database link's SQL filter shown cut to 300 characters, and connecting to a trusted database before asking about it. (#3314)
- A database link through an SSH tunnel to `127.0.0.1` reusing a local database's Always Allow for any SSH server. (#3314)
- Pairing accepting a redirect that opens TablePro, a web browser, a database URL or another remote resource. (#3325)
- A refused or unrecognized deep link writing its query values, SQL included, to the system log. (#3325)
- AI chat on an open connection ignoring a change to its AI policy until reconnect. (#3346)

## [0.79.0] - 2026-10-09

SSH tunnel, Cloudflare Tunnel and SOCKS proxy for Weaviate, Typesense and Elasticsearch.
An Elasticsearch connection takes several nodes and moves to the next when one stops answering.
MySQL 4.1 to 5.1 servers list and open their tables.
MongoDB, Redis, etcd and SAP HANA reads run at Read-Only and skip the Alert prompt.

### Added

- SSH tunnel, Cloudflare Tunnel, SOCKS proxy and tunnel command for Weaviate, Typesense and Elasticsearch. (#3277, #3278)
- Several nodes per Elasticsearch connection, moving to the next node when one stops answering. (#3281, #3283)

### Changed

- Starter or Team named on license gates, badges and the welcome window, in place of "Pro". (#3289)
- **One-time** in place of **Lifetime** for a license with no expiry in Settings > License. (#3289)
- **Share usage data**, with the report's fields listed, in place of **Share anonymous usage data** in Settings > General. (#3289)

### Fixed

- Kafka connections dialing a hidden localhost:9092 before the brokers listed in the form. (#3283)
- One unreachable Kafka bootstrap server using up the whole connect timeout. (#3283)
- A blank row in MongoDB Hosts saved as localhost:27017. (#3283)
- Elasticsearch connections to an IPv6 host failing with "Invalid host". (#3283)
- Cloudflare Tunnel offered for BigQuery, DuckDB and other drivers that cannot use it, until their plugin was installed. (#3278)
- Oracle NCHAR, NVARCHAR2 and NCLOB columns failing to load on databases with the UTF8 national character set. (#3280)
- MySQL 4.1 tables not listing, and opening with no columns, indexes or DDL. (#3284)
- Table Info, row counts, routines, triggers, foreign keys and the server dashboard failing on MySQL 4.1 to 5.1. (#3284)
- MySQL before 5.5 showing Korean, Japanese, Russian and other non-English query errors as garbled text. (#3284)
- Stop and the query timeout not stopping a query on MySQL 4.1. (#3284)
- Oracle grid saves storing NCHAR, NVARCHAR2 and NCLOB text as ¿ or editing the wrong row on a non-Unicode database. (#3282)
- MongoDB, Redis, etcd and SAP HANA reads confirmed at the Alert and Safe Mode levels and blocked at Read-Only. (#3290, #3292)
- MongoDB reads with `$nin`, `$mergeObjects`, `.limit()` or `getCollection` refused for read-only MCP clients. (#3290, #3292)
- MongoDB `remove()` and `drop ()` running without the dangerous query warning, and a JavaScript `delete` raising it. (#3290, #3292)
- `seq.NEXTVAL` and `NEXT VALUE FOR seq`, which advance a sequence, running at Read-Only and unconfirmed at Alert. (#3290, #3292)
- MongoDB `deleteMany()`, `updateMany()` and other writes treating a missing filter as `{}` and touching every document. (#3293, #3295)
- MongoDB `count()` on an aggregate stopping at 5,000,000 and counting only the documents not yet read. (#3293, #3295)

### Security

- Elasticsearch console paths starting with `//` sending the Authorization header to the host they named. (#3283)
- MongoDB writes hidden behind computed method names, escaped keys or a leading `--` passing as reads. (#3290, #3292)
- Elasticsearch writes passing Read-Only when the index name held `_search` or a GET carried a body. (#3290, #3292)
- Redis XAUTOCLAIM passing Read-Only and read-only MCP clients as a read. (#3290, #3292)
- SAP HANA helper built with Go 1.27.2, which fixes the crypto/tls flaw GO-2026-6607. (#3294)
- MongoDB reads writing through a shell function an earlier statement redefined. (#3293, #3295)
- A MongoDB raw filter row that failed to parse running as JavaScript in a table tab, even at Read-Only. (#3293, #3295)

## [0.78.0] - 2026-10-07

TablePro in French: pick Français in Settings > General.
Switching databases on PostgreSQL, Redshift and CockroachDB keeps the open transaction and temp tables.
Oracle fixes for column types, dates, LOBs and saving edits.

### Added

- Manage Macs link on the activation limit error, opening the tablepro.app page that removes a Mac from the license. (#3274)
- French localization for macOS, with a Français option in Settings > General. (#3267 by @exaland)
- BOOLEAN, JSON and VECTOR in the Oracle column type picker. (#3275)

### Changed

- PostgreSQL, Redshift and CockroachDB hold one connection per database, with TCP keepalives on idle ones. (#3271)
- Manage Account replaces Manage Billing in Settings > License. (#3274)

### Fixed

- Switching databases on a PostgreSQL connection reconnecting and dropping the open transaction and temp tables. (#3271)
- Switching back to a PostgreSQL, Redshift or CockroachDB database reloading its object list from empty. (#3273)
- Tab left on a previous database running on a shared connection that closed after 10 minutes idle. (#3271)
- Import and Copy To committing a transaction left open on the target connection. (#3271)
- Health check reconnecting a PostgreSQL session that was sitting in a failed transaction. (#3271)
- Each switch between connections in the connections strip reloading that connection's schema. (#3269)
- Opening a connection fetching every column of its schema twice. (#3269)
- Unsaved grid edits not kept with their tab after jumping to a tab of a background connection. (#3269)
- Users & Roles discarding staged changes and Undo after switching tab or connection. (#3269)
- Object source, ClickHouse parts, chart and map reloading after switching connection and back, and the map losing zoom. (#3269)
- History drawer dropping loaded pages and the selected entry after switching connection and back. (#3269)
- Assistant transcript, agent session highlight, inspector edits and Redis key filter reset by a connection switch. (#3269)
- Structure tab stuck on a cancellation error after switching connection while it loaded. (#3269)
- File handle leaked on each switch to a SQLite or Beancount connection. (#3269)
- Blank results pane instead of the data grid while a table loads, or after its load error is dismissed. (#3270)
- Edits saved against the wrong rows after a tab kept the previous table's primary key or row count. (#3270)
- Status bar stuck on Loading after cancelling a Safe Mode (Full) confirmation for a table. (#3270)
- Approving a Safe Mode (Full) confirmation running that table's query in a tab opened from a link meanwhile. (#3270)
- Restored table tab that never loads when another tab was opened before its window came forward. (#3270)
- Save writing a table's query into the SQL file whose tab the table was opened over. (#3270)
- Closing a database entry or connection, or disconnecting, rolling back an open transaction without asking. (#3272)
- Oracle column types shown wrong, such as NVARCHAR2(100) as nvarchar2(200) and TIMESTAMP as timestamp(6)(11). (#3275)
- Oracle DDL and SQL exports failing to restore a column with a default and NOT NULL, or a virtual column. (#3275)
- Oracle DATE values losing the time of day, and TIMESTAMP fractions cut to milliseconds or misread after a leading 0. (#3275)
- Oracle NCHAR and JSON values shown as `<decode error>`, BFILE values shown as NULL, and long decimals shown rounded. (#3275)
- Oracle UROWID and REF columns, and index-organized table ROWIDs, failing to load and resetting the connection. (#3275)
- Crash reading an Oracle time zone west of UTC, a negative INTERVAL DAY TO SECOND, or an integer of 20 or more digits. (#3275)
- Oracle edits and deletes failing for DATE, TIMESTAMP, LOB or RAW values, or saving nothing for NCHAR or JSON. (#3275)
- Oracle tables whose first column is a CLOB or BLOB failing to open. (#3275)
- Oracle BLOB columns in query results treated as text, and an empty result listing every column of the first table. (#3275)
- Copying an Oracle table to another database turning NUMBER(10) keys into decimals and BOOLEAN or JSON into text. (#3275)
- Importing into a new Oracle table proposing TEXT columns, which Oracle rejects. (#3275)

## [0.77.2] - 2026-10-05

### Added

- Requesty in Add Provider, an OpenAI-compatible router with its Base URL filled in. (#3128 by @Thibaultjaigu)

### Changed

- A new AI provider with several models and no default starts with no model picked. (#3128 by @Thibaultjaigu)
- Toolbar Save is a plain checkmark, and the Safe Mode icon is filled only at the two Full levels. (#3250, #3252)
- Actions, filter and Disconnect toolbar icons lose their circle on macOS 26 and later, and Actions its chevron. (#3250, #3252)

### Fixed

- Reasoning setting ignored on OpenRouter, OpenCode Zen, llama.cpp, MLX and custom AI providers. (#3128 by @Thibaultjaigu)
- Reasoning picker shown for Gemini and Ollama, where it changed nothing. (#3128 by @Thibaultjaigu)
- Image attachments offered for OpenRouter models that take text only. (#3128 by @Thibaultjaigu)
- Max output tokens ignored and image attachments rejected on Ollama. (#3128 by @Thibaultjaigu)
- AI provider failing with "Invalid endpoint" until relaunch after its Base URL was cleared. (#3128 by @Thibaultjaigu)
- Export in the Structure and object source views showing the Import icon. (#3250, #3252)
- VoiceOver reading the welcome window and Integrations filter menus as "chevron.pulldown". (#3250, #3252)
- Database icon filled in the database switcher and query editor, outline in the toolbar and sidebar. (#3250, #3252)
- Status bar buttons a point or two taller or shorter than each other depending on their icon. (#3250, #3252)
- Highlighted row in the database and connection switchers drawn as white text on a grey fill. (#3249, #3251)
- Second "#" column showing beside the row numbers when the data grid bounces past its left edge. (#3254)
- Last column's divider sitting on the grid's right edge, where it could not be dragged to resize. (#3254)
- Cells keeping their old width or order while a column is resized or dragged, until the mouse is released. (#3254)
- Resize cursor showing a few points from a column divider, where a drag moved the column instead. (#3254)
- Elasticsearch, Typesense and Weaviate request bodies underlined as syntax errors although they run. (#3255)
- Wildcard index paths such as `GET /_cat/indices/*` underlined as an unterminated comment. (#3255)
- Brackets in Redis and etcd command arguments underlined as unmatched. (#3255)
- Colons in Elasticsearch URLs, Redis keys and SurrealDB record IDs read as query parameters, holding the run. (#3255)
- Format Query on Elasticsearch, Typesense and Weaviate joining the body onto the request line and changing the URL. (#3263)
- Format Query changing Redis keys, etcd paths and SurrealDB record ids, such as `user:1` into `user :1`. (#3263)
- Sidebar Show All running a MongoDB command on Elasticsearch, Typesense and Weaviate, and a Redis command on etcd. (#3263)
- Change preview on Elasticsearch, Typesense and Weaviate rewriting a stored `{"$oid": …}` as `ObjectId(…)`. (#3263)
- Preview SQL and other wrapped text splitting a quoted name such as `"public"."reviews"` across two lines. (#3263)
- Counts reading "3 table to export" in the Export dialog, and "1 rows" in the result status bar and query plan. (#3256)
- Copy To into PostgreSQL, SQLite, DuckDB or Oracle failing on an index name repeated in the copy or the target. (#3258, #3264)
- Copy To review breaking a long ENUM type mid-word, and not naming the table each type change belongs to. (#3258)
- Safe Mode's Touch ID prompt reading "TablePro is trying to Authenticate to execute database operations." (#3256)
- No VoiceOver name on pickers and fields such as the AI provider pop-up, CSV NULL text, Copy To and Create Table. (#3256, #3265)
- Crash when VoiceOver reads Settings > License while a license appears in it. (#3265)
- Shortcuts Add Row and Add Rows listing no tables until a database or schema is picked, which SQLite never offers. (#3259)
- Shortcuts Table and Database or Schema pickers showing an empty list instead of why the connection failed. (#3266)
- Server Dashboard's metrics staying on a spinner, and slow queries never refreshing. (#3257)
- Users & Roles privilege checkboxes, Review & Apply and "Modified" not updating after a click. (#3257)
- Users & Roles object tree keeping its old rows after a search or a switch to Granted, until something else changed. (#3262)
- Users & Roles search results showing a disclosure triangle that opened onto nothing. (#3262)
- Count Exactly on a Redis database leaving the estimate in place. (#3257, #3262)
- Redis tab narrowed by its key pattern or type showing the whole database's key count as its "~" total. (#3262)
- Status bar truncating the row count and Count Exactly instead of dropping to a narrower layout. (#3257)
- Query editor bar cut off, with the editor's text over it, when the editor pane is at its smallest. (#3257)
- Long column names drawn over their type in the ER diagram. (#3257)
- Beancount BQL results showing a position as raw JSON, tags and links as a JSON list, and booleans as 1 or 0. (#3260)
- Beancount BQL results, tables, directive metadata and transaction tags empty with `rledger` 0.23 and later. (#3260)
- Beancount balances listing a commodity held in several lots once per lot on `rledger`. (#3260)

## [0.77.1] - 2026-10-03

### Added

- New… beside Browse… for SQLite, DuckDB and libSQL database files, to name a database that does not exist yet. (#3248)

### Changed

- `$1` in a regular-expression Replace in the SQL editor inserts the capture group, as in data files. (#3245)

### Fixed

- Find panel Replace editing the wrong text after the first replacement, and crashing when a match ran past the end. (#3245)
- Replace All crashing on a space in an indent or after Clear Query, and wrapping quotes and brackets in pairs. (#3245)
- Replace All taking minutes on a few thousand matches, and two Replace clicks undoing as one step. (#3245)
- Replace and All offered in read-only editors, clearing the matches without changing the text. (#3245)
- A collapsed fold hiding the wrong text after Replace All. (#3245)
- Regular-expression Replace in data files inserting the wrong capture text when a replacement changes length. (#3245)
- Import into Table from a data file naming the sheet, table, error reports and history after a temporary copy. (#3238)
- Query editor staying put when Cmd+Up, Cmd+Down or a long paste moves the caret out of view. (#3239, #3242)
- Clear Query, a favorite, history entry or AI fix sometimes not reaching the editor, or typing restoring the old query. (#3242)
- Run, Explain and AI actions using the caret from before a find or a jump to a result's statement. (#3242)
- Use Selection for Find reverting to the previous search term once the caret moves. (#3242)
- Connections strip entries cutting off the database or schema line and crowding the icon against the highlight. (#3244, #3247)
- Connections strip resting partway through an entry after the sidebar size changed. (#3247)
- Oracle closing TablePro, or failing with "unexpected message", while loading rows with SDO_GEOMETRY or BLOB columns. (#3241, #3246)
- Oracle closing TablePro when a query is stopped or the connection closed while rows are still loading. (#3241, #3246)
- Oracle object columns such as SDO_GEOMETRY labelled "unknown" and showing a placeholder instead of NULL. (#3241, #3246)
- DuckDB Browse… offering any file, and SQLite Browse… dimming SQLite databases saved without a known extension. (#3248)
- File > Open File… dimming folders reached through a symlink or a Finder alias. (#3248)

## [0.77.0] - 2026-10-02

SAP HANA connections, with the driver installed from Settings > Plugins.
Folders for tables and views in the sidebar, synced between Macs over iCloud.
Imports that remember each table's column mapping, and connect and query timeouts per connection.

### Added

- SAP HANA database driver plugin. (#1966, #3169 by @J2TeamNNL)
- Column mappings remembered per table for CSV, JSON and Excel imports, plus Match by Name and Match by Position. (#3172, #3183)
- Folders for tables and views in the sidebar, synced between Macs over iCloud. (#3167, #3189, #3226)
- Shift JIS, EUC-JP, GB 18030, Big5, EUC-KR and UTF-16 options for CSV and SQL import. (#3192)
- Per-connection connect and query timeout controls in connection Options. (#2525, #3230)

### Changed

- Clipboard URL banner for every scheme Import from URL accepts, `+ssh` URLs included. (#3207)

### Fixed

- Copy as UPDATE and INSERT including identity, computed and generated columns, which SQL Server refuses. (#3219, #3231)
- Copy as UPDATE matching a composite key on its first column only, or on unsaved edits instead of the stored row. (#3231)
- Copy as UPDATE and INSERT leaving out the table's schema. (#3231)
- Edits and pasted rows staged before a table's structure loaded writing identity and computed columns on save. (#3231)
- SQL Server `rowversion` and system-versioned period columns editable, and Add Row failing on a table with one. (#3231)
- SQL Server identity and computed columns not recognized in a table or schema whose name contains a dot. (#3231)
- Saves failing on a SQL Server table without a primary key that has an `ntext`, `text`, `xml` or `image` column. (#3231)
- New SQL Server row dropping a value when a same-named table in another schema has an identity column of that name. (#3231)
- Set Value > Default on SQL Server and Oracle storing the text `__DEFAULT__`. (#3231)
- New Snowflake, Teradata and Trino rows storing `__DEFAULT__` in columns left to their default. (#3231)
- Oracle identity and virtual columns offered for editing, and Add Row failing on a table that has one. (#3231)
- Restore Previous Values bringing a deleted SQL Server or PostgreSQL row back under a new identity key. (#3231)
- iOS row editor and Add Row writing SQL Server identity and computed columns. (#3231)
- Save disabled for Kafka connections set to Verify Identity without a CA file. (#3169 by @J2TeamNNL)
- Crash on `inf` or `nan`, text like `007` stored as a number, and blobs stored as text on remote libSQL. (#3174)
- External Clients level and Cloudflare, Cloud SQL, SOCKS and Tunnel Command settings reset by an iCloud sync. (#3175)
- iOS row editor saving the placeholder of a long text or binary value over the full value. (#3177)
- Explain Analyze running write statements on Read-Only connections and skipping the Alert and Safe Mode confirmation. (#3176)
- Remote deletions of connections, groups, tags, SSH profiles and table favorites applied with their sync category off. (#3179)
- **Local only** connections taking edits and deletions made on another device. (#3178)
- Saved filters, layout, favorite and Recent entry kept by a table dropped or renamed from a query tab or MCP client. (#3196)
- Column header sort on Redis, etcd and Kafka re-running the last command with `ORDER BY` appended. (#3182)
- Import sheet ignoring a CSV or Excel option change until the next edit, then resetting the column mapping. (#3183)
- Import sheet showing an earlier table's columns after switching tables while the first was still loading. (#3183)
- CSV and JSON imports failing on every row, or writing a skipped field, when two fields differ only by case. (#3183)
- CSV and Excel imports reading a column under the wrong header when headers repeat or a blank one comes first. (#3183)
- Import sheet's Try Again for an existing table discarding the column edits made for a new table. (#3183)
- Favorites tab missing tables starred in other schemas, and all of them on Oracle, Snowflake, BigQuery and Trino. (#3200)
- etcd SSL Mode that the driver ignored, and etcd URLs that lost or faked TLS on import and Copy as URL. (#3186)
- Export dialog offering a SQL row scope on MongoDB, Redis and other engines without SQL. (#3197)
- CSV, XLSX and MQL exports ignoring a table's row filter, row limit and column choice. (#3197)
- MQL export rounding 64-bit integers past 2^53 and restoring whole doubles and small 64-bit integers as 32-bit ones. (#3197)
- XLSX export writing duplicate sheet names that Excel only opens after a repair. (#3197)
- Oracle, Snowflake and Dameng `NUMBER` rounded or left empty, and `DECIMAL` losing digits, in Parquet exports. (#3195)
- Oracle `BINARY_FLOAT` and `BINARY_DOUBLE` columns written as text in Parquet exports. (#3195)
- PostgreSQL `money` values written as null in Parquet exports. (#3195)
- Files left behind when a multi-table Parquet export is stopped between tables. (#3195)
- Filter-bar BETWEEN refused on Typesense and Weaviate, and given the wrong lower bound on BigQuery. (#3193)
- SurrealDB between, matches regex, is empty and raw filters run as equality, and is not empty showing only empty rows. (#3218)
- SurrealDB edits to `in` and `out` dropped without a word when the same row had another edit. (#3218)
- Cassandra filter error telling MCP clients to use a Match All control they do not have. (#3193)
- Japanese, Chinese and Korean text in CSV, TSV and SQL files opening as garbled characters. (#3192)
- Every row of a UTF-16 data file rewritten on save. (#3192)
- Latin-1 and Windows-1252 SQL dumps importing double-encoded text through their own `SET NAMES`. (#3192)
- Data file window stuck on an error after reloading it with the wrong encoding. (#3192)
- Encoding chosen in File Properties lost when another app changes the file. (#3192)
- No columns found for a JSON Lines file over 256 KB with non-ASCII text. (#3192)
- VoiceOver reading the data file status bar's delimiter and encoding as only "File format". (#3192)
- CSV import writing bytes it could not read into the table as Latin-1 text. (#3192)
- Data file window picking up another app's in-place writes on HFS+ and exFAT volumes. (#3192)
- Wrong row number and blank-looking characters in the data file save error for text the encoding cannot store. (#3192)
- Yen sign failing to save in Shift JIS and EUC-JP data files and SQL files. (#3192)
- CSV import with single quotes merging rows at a double quote inside a field. (#3192)
- Binary values in Latin-1 and Windows-1252 SQL dumps imported as different bytes. (#3192)
- Shortcuts rejecting CSV and JSON files that are not UTF-8. (#3192)
- Shortcuts Add Row and Add Rows rejecting CSV with CRLF or CR line endings as having no data. (#3224)
- iOS Info tab showing a DuckDB connection as a server at 127.0.0.1:3306 instead of its file. (#3224)
- iOS `SELECT * FROM` template writing `LIMIT 100` on SQL Server, Oracle and Redis, and leaving out the selected schema. (#3224)
- iOS keeping the query history of deleted connections, and the passwords of connections deleted on another device. (#3224)
- iOS history list showing a repeated query twice until the connection is reopened. (#3224)
- Redis Cluster through a tunnel failing to connect with advice to set Connection Mode to Cluster. (#3190)
- Redis `SCAN` typed in a query tab showing one page of keys with no next cursor to continue from. (#3190)
- etcd `lease revoke`, `auth disable` and user or role deletes skipping confirmation, and list commands gated as writes. (#3188)
- Mac Alert (Full), Safe Mode and Safe Mode (Full) levels dropped to Alert by any edit to the connection on iOS. (#3181)
- `pg_terminate_backend`, `nextval` and other state-changing calls treated as reads by Safe Mode and external clients. (#3184)
- `EXPLAIN ANALYSE` treated as a plain `EXPLAIN` that does not run its statement. (#3184)
- Safe Mode level lost when importing a connection file from Mac to iOS or from iOS to Mac. (#3185)
- Undo and Redo in a tab with unsaved edits replaying another tab's changes against the wrong rows. (#3180)
- Import sheet creating, emptying or filling tables in another database after a database switch in another window. (#3191)
- Import sheet discarding a new table's column edits when a CSV or Excel option changes. (#3191)
- JSON import leaving out fields first seen after row 200, and typing columns from those rows alone. (#3194)
- No fields found in a JSON Lines file with CRLF line endings. (#3194)
- JSON Lines rows with U+2028, U+2029 or U+0085 in a string failing to import, and invalid UTF-8 imported as U+FFFD. (#3194)
- JSON Lines import stalling while GitHub Copilot is enabled. (#3194)
- App pausing while renaming or dropping a database or schema that holds many favorite tables. (#3201)
- iCloud sync mixing up two favorite tables whose names contain a vertical bar. (#3201)
- iCloud sync sending a save and a deletion for an item starred again or renamed back before the sync ran. (#3201)
- Favorite table starred again while its removal was syncing to iCloud disappearing when the sync finished. (#3201)
- Table favorites, saved queries and column layouts of **Local only** connections syncing to iCloud. (#3201)
- Database favorites and column layouts removed on another Mac staying on this one. (#3201)
- Table Transfer emptying a destination table, then failing, when two source columns map to one column. (#3183)
- MongoDB, Elasticsearch, Typesense and SurrealDB saving a long array or object shortened for display as the cut text. (#3208)
- MongoDB refusing text like `[DRAFT] Chapter one...` as a value shortened for display. (#3208)
- Clipboard URL banner turning `sslmode=verify-full` or `verify-ca` into Required and ignoring `sslmode=disable`. (#3207)
- Import from URL ignoring `ssl=1`, `ssl=require` and `ssl=0`. (#3207)
- Registry plugins refused as needing a newer TablePro on releases the registry still publishes binaries for. (#3202)
- Query timeout overrides dropped by Mac sync and connection exports. (#2525, #3230)
- Connection checks interrupting a query, import or export still in progress after five minutes. (#2525, #3230)
- Connection timeout errors naming the database when an SSH bastion stalled. (#2525, #3230)
- In-flight connection attempts restoring an edited connection's previous server, name, tags or Safe Mode. (#2525, #3230)
- Local libSQL writes reporting success after a lock wait reached its query timeout. (#2525, #3230)
- Failed remote SQLite refreshes mixing a new WAL or journal with the previous cached database. (#2525, #3230)
- Remote SQLite snapshots left on the server after a connection timeout. (#2525, #3230)
- Release highlights in the update dialog run together into one paragraph. (#3202)
- Removed and Deprecated listed after Fixed in GitHub release notes. (#3202)
- PostgreSQL 18 virtual generated columns written without their expression in Show DDL, Copy DDL and SQL export. (#3199)
- Empty Check Constraints tab and no check constraints in MCP `describe_table` on CockroachDB. (#3199)
- Connect errors a server answered through PGlite, such as a missing database, reported as an unreachable socket server. (#3199)
- REINDEX VERBOSE offered on PostgreSQL 9.1 to 9.4, where it fails, and ignored when reindexing a whole database. (#3199)
- PGlite saying it cannot change the order of a table's columns. (#3199)
- `Use ~/.pgpass` toggle named `Use Password File` on Redshift and CockroachDB. (#3199)
- etcd Delete and Truncate on `(root)` erasing the whole Key Prefix Root, or sibling keys when it has no trailing `/`. (#3204)
- etcd commands and saved edits reaching a different key when the key starts with a combining mark. (#3204)
- etcd Value edits and key renames detaching the key's lease. (#3229)
- etcd non-Key filters failing with "Unknown command: select", and Key filters ignoring most operators and OR. (#3229)
- etcd Key contains and starts with filters also matching keys whose value holds the text. (#3229)
- etcd commands with a flag before the key, such as `del --prefix /app`, failing with "requires a key". (#3229)
- Blank etcd TLS Mode on new connections, an untranslated Disabled option, and a Verify CA error naming Advanced fields. (#3229)
- Elasticsearch, Typesense and SurrealDB exports cutting arrays and objects over 10,000 characters into broken JSON. (#3205)
- Server dashboard Slow Queries panel failing on every refresh on SQL Server. (#3203)
- Server dashboard sessions, slow queries, connection count and active query count failing on Redshift. (#3203)
- Missing Terminate button on ClickHouse server dashboard sessions that MCP could terminate. (#3203)
- SQLite server dashboard showing Cache Size as "-2000 pages". (#3203)
- Untranslatable "% used" on the Typesense server dashboard. (#3203)
- SQL Server and ClickHouse server dashboards listing their own monitoring session. (#3203)
- Client certificate and key dropped by SSH, Cloudflare, SOCKS, Tunnel Command and Cloud SQL tunnels. (#3198)
- SOCKS proxy dialing the hidden Host instead of the first host-list entry. (#3198)
- "SSH password rejected" shown for a Password-auth SSH tunnel with no saved password. (#3198)
- Literal backticks in cloudflared, cloud-sql-proxy, SSH config, remote command and dump tool install messages. (#3198)
- Tunnel command preview showing port 0 or the wrong host when Port is blank or the connection uses a host list. (#3198)
- SSH tab host-list warning citing replica set failover for Redis and Kafka, and implying Sentinel works over a tunnel. (#3198)
- Weaviate exports failing after the first 10,000 objects of a collection. (#3217)
- Weaviate Raw Filter row sent as a filter on a property named `__RAW__`. (#3217)
- MongoDB restore into a database with a different name restoring nothing and reporting success. (#3222)
- MongoDB Backup Dump and Restore ignoring the connection's Auth Database, Hosts list, SRV and TLS options. (#3222)
- Restore confirmation claiming existing objects are overwritten on PostgreSQL, MongoDB, SQLite, SQL Server and DuckDB. (#3222)
- MongoDB exports dropping fields first seen after document 200, and typing a field null in the first 200 as text. (#3213)
- ClickHouse query timeout never reaching the server, and capped SELECTs failing at 60 seconds whatever it is set to. (#3223)
- Stop on a ClickHouse SELECT leaving the query running on the server. (#3223)
- ClickHouse connect errors such as a wrong password or unknown database shown as "Failed to establish connection". (#3223)
- ClickHouse client certificate and key never sent to servers that require mutual TLS. (#3223)
- Row limit on Copy To and scoped exports failing with a syntax error on SQL Server, Oracle and Teradata. (#3220)
- Copy To on a foreign table, sequence, system table or external table preselecting every object in the schema. (#3220)
- Copy To between two schemas of one DuckDB or PGlite connection refused with a message about comparing databases. (#3220)
- iPhone and iPad reading a Safe Mode level they do not recognize from iCloud as Off. (#3214)
- MCP `describe_table` results rejected by clients that check them against the tool's output schema. (#3228)
- MCP `export_data` writing numbers and booleans as strings in JSON and SQL output, and binary values as base64 text. (#3228)
- MCP `focus_query_tab` reporting a tab focused while its window stayed on another tab or connection. (#3228)
- MCP `browse_table` ignoring a sort on a column the table does not have and returning unsorted rows. (#3228)
- MCP `stop_server_session` blaming the engine for a mistyped process id, or for cancel on SQL Server and ClickHouse. (#3228)
- MCP `question_to_sql` prompt promising every table but describing only the first six and telling the model to stop. (#3228)
- Compare missing DuckDB rows keyed by a binary column and writing DuckDB binary values as text in sync scripts. (#3228)
- Linked Folder and Team Library connections never asking for a password and failing to sign in. (#3227)
- Old Team Catalog entry left beside the new one after a renamed connection is published again. (#3227)
- Team Catalog folder panel sending teammates to a Settings > Linked Folders pane that does not exist. (#3227)
- Empty Team Library after joining a team or activating a Team license, until the next relaunch. (#3227)
- **Publish to Team Library…** sharing connections with the whole team without asking first. (#3227)

### Security

- Plaintext passwords saved with the query tab that Open in Query Editor opens from Users & Roles. (#3212)
- Redis Verify Identity accepting a server certificate issued for another host. (#3206)
- Pre-connect script and other local-only settings sent in TablePro links, connection exports and the Team Library. (#3227)

## [0.76.1] - 2026-09-29

### Changed

- No header sort, **Match any** or automatic row count on Cassandra and ScyllaDB tables. (#3164 by @yordis)
- Read-only CQL editor results on Cassandra and ScyllaDB. (#3164 by @yordis)

### Removed

- Verify CA in the SSL mode picker for new Oracle connections on iPhone and iPad. (#3171 by @datlechin)

### Fixed

- Endless reconnects after a server began requiring TLS, dropped it, or rejected the client certificate or key. (#3170 by @datlechin)
- Reconnect status showing "The connection stopped responding" instead of the certificate error behind it. (#3170 by @datlechin)
- ClickHouse host lookup failures reported as a TLS hostname mismatch. (#3170 by @datlechin)
- Trino on port 443, and ClickHouse on 443 or 8443, sending plain HTTP to an HTTPS port. (#3166, #3168 by @J2TeamNNL)
- Verify modes refusing to save without a CA file on SQL Server, and Verify Identity on Trino and ClickHouse. (#3168 by @J2TeamNNL)
- Trino certificate failures shown as "Query was cancelled", and PEM CA files rejected. (#3168 by @J2TeamNNL)
- Raw HTML error pages in Trino connection errors. (#3168 by @J2TeamNNL)
- ClickHouse Verify Identity ignoring the chosen CA certificate. (#3168 by @J2TeamNNL)
- Missing "no TLS fallback" warning under Preferred for Trino. (#3168 by @J2TeamNNL)
- Welcome window toolbar growing and captioning its search field after choosing Icon and Text. (#3146 by @shuvroroy)
- Syntax error on opening, paging or filtering a Cassandra or ScyllaDB table. (#3164 by @yordis)
- Save dropping edited numbers, dates, UUIDs and booleans on Cassandra and ScyllaDB while reporting success. (#3164 by @yordis)
- `decimal` and `varint` values shown as hex, and `time` values cut to milliseconds, on Cassandra and ScyllaDB. (#3164 by @yordis)
- User-defined types, tuples, `duration` and `vector` values shown garbled, empty or as hex on Cassandra and ScyllaDB. (#3164 by @yordis)
- Deleting several Cassandra or ScyllaDB rows at once, or one row with a composite key, failing with a syntax error. (#3164 by @yordis)
- **Add Row** silently replacing a Cassandra or ScyllaDB row that had the same primary key. (#3164 by @yordis)
- Cassandra and ScyllaDB query results stopping at 100,000 rows without saying so. (#3164 by @yordis)
- Cassandra Structure tab offering column and index edits that failed at Save. (#3164 by @yordis)
- Functions, aggregates and triggers missing from the sidebar on ScyllaDB. (#3164 by @yordis)
- Cassandra trigger and function source that failed when run as CQL. (#3164 by @yordis)
- CQL `BATCH` split at its inner semicolons in the query editor and in SQL file import. (#3164 by @yordis)
- A CQL column named `case` making the query editor run the next statement with its `CREATE TABLE`. (#3164 by @yordis)
- Generic icons for ScyllaDB, libSQL, Teradata, Trino and Cloudflare R2 SQL in the iOS widget, and ScyllaDB in the app. (#3164 by @yordis)
- SSL/TLS hint recommending settings for DataStax Astra, which does not connect. (#3164 by @yordis)
- A result on a plugin-browsed engine taking the selected tab's table when it finished in another tab. (#3164 by @yordis)
- Saves on engines whose plugin writes the rows running changes out of order after an edit was undone. (#3164 by @yordis)
- Trino following a proxy's redirect, sending the query and password to another address or over plain HTTP. (#3168 by @J2TeamNNL)
- Trino and etcd mutual TLS crashing on RSA PRIVATE KEY files, rejecting other keys, and copying them to the keychain. (#3168 by @J2TeamNNL)
- `jdbc:` URLs rejected by Import from URL, and their `user` and `password` parameters ignored. (#3168 by @J2TeamNNL)
- Imported Trino and ClickHouse URLs with `SSL=true` skipping certificate checks, and Trino's `SSLVerification` ignored. (#3168 by @J2TeamNNL)
- Browser and `open` links ignoring the driver's default SSL mode, such as Preferred for PostgreSQL and MySQL. (#3168 by @J2TeamNNL)
- Copied connection URLs losing SSL Disabled. (#3168 by @J2TeamNNL)
- ClickHouse certificate failures under Verify CA, or with a CA file, reported as a generic connection failure. (#3168 by @J2TeamNNL)
- etcd rejecting a PEM CA certificate. (#3168 by @J2TeamNNL)
- Teradata widening an unreadable CA file to the system trust store. (#3171 by @datlechin)

### Security

- Trino password or access token sent in plain text when SSL Mode is Disabled. (#3168 by @J2TeamNNL)
- Verify CA without a CA certificate accepting a certificate for any host on Trino, ClickHouse and etcd. (#3168 by @J2TeamNNL)
- Verify CA without a CA certificate accepting a certificate for any host on Kafka, Oracle and Teradata. (#3171 by @datlechin)

## [0.76.0] - 2026-09-28

Agent mode: one AI session that works across the whole connection window, with every statement it ran.
A Data Files window for CSV, JSON, Excel and compressed files, with find and replace, column statistics and cleanup.
MongoDB documents inserted and edited as Extended JSON, and fields renamed or removed from the Structure tab.
Tools from your own MCP servers, available to AI sessions from Settings > Integrations.
The table list beside the table browser on iPad, and a sample database on iPhone and iPad.

### Added

- **Insert Document…** and **Edit Document…** for MongoDB, written as Extended JSON. (#3132, #3140, #3152 by @datlechin)
- **Remove Field** for MongoDB cells, and **No Field** for a field a document does not have. (#3132, #3160 by @datlechin)
- **Agent** mode: one session with the whole connection window, sessions to start and delete, and what each one ran. (#3041 by @datlechin)
- Row previews and the query editor sized to the display on iPad and on iPhone Duo's inner display. (#3035 by @datlechin)
- Table list and table browser side by side on iPad and on iPhone Duo's inner display. (#3035 by @datlechin)
- **View > Mode**, with **Toggle Agent Mode** on ⌥⇧⌘A. (#2384 by @J2TeamNNL)
- Safe Mode held at **Alert** while Agent mode is on, with your level restored on the way out. (#2384 by @J2TeamNNL)
- **Open in Agent Mode** on a connection in the welcome window. (#2384 by @J2TeamNNL)
- **Show recent connections** and **Clear Recent** in **Settings > General > Connections**. (#3134 by @shuvroroy)
- **Outside MCP Servers** in Settings > Integrations, letting a session call tools on an MCP server you run. (#2384 by @J2TeamNNL)
- Per-connection allowlist for an outside MCP server, with its token in the Keychain and neither synced. (#2384 by @J2TeamNNL)
- Welcome sheet on iPhone and iPad, asking once about iCloud sync and usage data. (#2980 by @datlechin)
- Sample database on iPhone and iPad, opened from the empty connection list or the **More** menu. (#2980 by @datlechin)
- What's New on iPhone and iPad after an update, and under **Settings > About**. (#2980 by @datlechin)
- Tips in the iOS connection list for swiping to favorite, touch and hold, and tag search. (#2980 by @datlechin)
- Acknowledgements and a privacy policy link under **Settings > About** on iPhone and iPad. (#2980 by @datlechin)
- Privacy manifest for the iOS app. (#2980 by @datlechin)
- Oracle `DBMS_OUTPUT` lines shown with the statement that printed them, and in a new **Output** result view. (#2990 by @datlechin)
- Oracle transactions opened with `SET TRANSACTION`, `SAVEPOINT` or `LOCK TABLE`, held until `COMMIT` or `ROLLBACK`. (#3001 by @datlechin)
- **Highlight When Focused** on the AI chat input's context menu, for turning its colored focus highlight off. (#2995, #3010 by @datlechin)
- Several label columns beside the key in the foreign key picker, for a parent row only told apart by a combination. (#2996, #3009 by @datlechin)
- **Saved Filters** in **Filter Settings**, for restoring a table's filter without running it, or not saving it. (#3006, #3026 by @datlechin)
- **Always Show Filter Bar** in **Filter Settings**, as an option of its own. (#3026 by @datlechin)
- Numbered databases on Valkey 9 clusters with `cluster-databases` above 1. (#3039 by @datlechin)
- `DB <index> <command>` in the Redis editor, running one command on another database. (#3039 by @datlechin)
- Explain for Teradata. (#3039 by @datlechin)
- **Actions** menu in the connection window's toolbar, with the commands for the tab you are on and every import format. (#3041 by @datlechin)
- **File > Import > Import Data From**, for choosing the import format from the menu bar. (#3041 by @datlechin)
- **File > Session**, with the agent session commands and the assistant's conversation commands. (#3041 by @datlechin)
- Eight more rebindable commands in **Settings > Keyboard**, among them the sidebar's lists and the session commands. (#3041 by @datlechin)
- **Global** on a saved query folder's menu, for a folder every connection shows. (#3052 by @datlechin)
- DynamoDB reads that query the table, a local index or a global index when the grid's filters allow it. (#3077 by @datlechin)
- Create Table form for DynamoDB: keys, capacity, table class, deletion protection and secondary indexes. (#3077 by @datlechin)
- DynamoDB API requests in the editor, such as `CreateTable {…}`, `UpdateTimeToLive {…}` and `BatchWriteItem {…}`. (#3077 by @datlechin)
- DynamoDB point-in-time recovery, deletion protection, stream, class and billing under **Maintenance**. (#3077 by @datlechin)
- Adding and dropping a DynamoDB global secondary index from the **Structure** tab. (#3077 by @datlechin)
- Nested DynamoDB attribute paths in the filter bar and autocomplete. (#3077 by @datlechin)
- **DynamoDB Local (no credentials)** auth method. (#3077 by @datlechin)
- Items read and read units for a DynamoDB browse in the result status bar. (#3077 by @datlechin)
- Tables from every schema in Open Quickly and the sidebar filter, and `schema.table` searches in both. (#3048, #3060 by @datlechin)
- Recent-tab switching on Control-Tab, with a list of the window's tabs while Control is held. (#2524, #3061 by @datlechin)
- **Extensions** for SQLite and local libSQL connections, loading sqlite-vec, SpatiaLite and other libraries on connect. (#2502, #3064 by @datlechin)
- **Filter** in a data grid cell's context menu, for narrowing a table to rows sharing that cell's value. (#3066, #3101 by @datlechin)
- Version history for saved queries, with **Restore This Version**. (#2505, #3076 by @datlechin)
- Git status letters, history and **Discard Changes…** for files in a linked SQL folder. (#2505, #3076 by @datlechin)
- Whether a materialized view can be refreshed concurrently, on its **Indexes** tab. (#2522, #3063 by @datlechin)
- Invalid PostgreSQL indexes named on the table's **Indexes** tab. (#3075 by @datlechin)
- Expression keys typed into an index's **Columns** cell, such as `lower(email)`. (#3080 by @datlechin)
- `TablePro` as the application name on PostgreSQL, Redshift, CockroachDB and PGlite, `TablePro Metadata` for metadata. (#3106 by @datlechin)
- `GO` batch separators in SQL Server scripts, and a result tab for every result set a batch returns. (#3078, #3105 by @datlechin)
- SQL Server `PRINT` output and informational messages in the **Output** result view. (#3105 by @datlechin)
- **Review with AI** in the query editor bar, the **Query** menu, the editor's context menu and the `/review` command. (#3104 by @datlechin)
- **Data Files** window for CSV, TSV, pipe-separated, `.txt` and `.dat` files, replacing the CSV inspector. (#3107 by @datlechin)
- JSON and JSON Lines files opened and edited as a table, with nested values kept as JSON text. (#3107 by @datlechin)
- Excel `.xlsx` workbooks opened read-only, one tab per sheet. (#3107 by @datlechin)
- Compressed data files such as `.csv.gz` opened read-only. (#3107 by @datlechin)
- Find & Replace across a whole data file, with Match Case, Whole Words and regular expressions. (#3107 by @datlechin)
- **Search All Columns** in the data file window's toolbar. (#3107 by @datlechin)
- Column statistics for a data file, with top values that filter the file when clicked. (#3107 by @datlechin)
- Row Details pane in data file windows on ⌥⌘I. (#3107 by @datlechin)
- **Edit > Data**: Fill Down, Set Cells to Value, Trim Whitespace, Change Case, Replace in Column, Remove Duplicate Rows. (#3107 by @datlechin)
- Export from a data file window to every bundled format, for all, filtered or selected rows. (#3107 by @datlechin)
- **Import into Table** from a data file window, into an open connection's import sheet. (#3107 by @datlechin)
- **Text Encoding** in a data file's Save As panel. (#3107 by @datlechin)
- `BSONSymbol()` in the MongoDB shell. (#3150 by @datlechin)
- `MinKey`, `MaxKey`, `Code`, `DBRef` and the legacy UUID helpers in MongoDB shell autocomplete. (#3158 by @datlechin)

### Changed

- **Base URL** in place of **Endpoint** in an AI provider's settings, with the resolved request URL shown under it. (#3040, #3042 by @datlechin)
- 537 driver and import/export strings offered for translation, where they had only ever shown in English. (#2976 by @datlechin)
- Middle-dot separators dropped from the assistant transcript, slash command list and model picker. (#3018 by @datlechin)
- Every plugin bundle compiled under the same concurrency settings as the app that loads it. (#2384 by @J2TeamNNL)
- Release C optimization and link-time optimization scoped to the app, not to its Swift package dependencies. (#2384 by @J2TeamNNL)
- Assistant conversations belong to one connection, and outlive the window that opened them. (#2384 by @J2TeamNNL)
- iCloud sync and usage data on iPhone and iPad stay off until you turn them on. (#2980 by @datlechin)
- Group rows in the iOS connection list take swipe actions and show even when no connection is saved. (#2980 by @datlechin)
- Typed entry beside the stepper for number settings in the connection form. (#3038 by @datlechin)
- Connection window toolbar cut to eight controls that follow the tab and the mode, the rest in **Customize Toolbar**. (#3041 by @datlechin)
- **Tables** and **Favorites** chooser moved from the toolbar to the top of the sidebar. (#3041 by @datlechin)
- One header for the Inspector and the Assistant, with a picker between them and their commands in its menu. (#3041 by @datlechin)
- **Fields** / **JSON** and the JSON view's options moved into the Inspector's header menu. (#3041 by @datlechin)
- Pencil for the Inspector's unsaved-edit marker and a spinner for the AI chat's typing indicator. (#3041 by @datlechin)
- Middle-dot separators dropped from the query history rows. (#3107 by @datlechin)
- Connection marked with a tinted symbol rather than a color dot in the query history rows. (#3041 by @datlechin)
- Safe Mode list offering only the levels a connection allows, with the reason under it and in the toolbar tooltip. (#3041 by @datlechin)
- DynamoDB maps, lists and sets shown as plain JSON and edited in the JSON editor. (#3077 by @datlechin)
- DynamoDB column types named as the AWS console names them: String, Number, Map, String Set. (#3077 by @datlechin)
- DynamoDB region taken from the AWS profile when the connection names none. (#3077 by @datlechin)
- DynamoDB table counts left to **Count Exactly**, with no automatic full-table count. (#3077 by @datlechin)
- DynamoDB table DDL shown as the `CreateTable` request that recreates it. (#3077 by @datlechin)
- Plain HTTP DynamoDB endpoint refused for any host but this Mac, instead of switched to HTTPS. (#3077 by @datlechin)
- ClickHouse materialized views read-only in the data grid, as on every other engine. (#3072 by @datlechin)
- **Show Previous Window Tab** and **Show Next Window Tab** for window tabs, with no default shortcut. (#3061 by @datlechin)
- SQLite 3.53.4 built into the SQLite and libSQL drivers in place of the macOS copy. (#3064 by @datlechin)
- SQL Server scripts run outside an app-opened transaction, as in SQL Server Management Studio. (#3078, #3105 by @datlechin)
- One-time reset of Open Quickly's Recent query history, and of its objects on connections that switch databases. (#3082 by @datlechin)
- Other-schema tables for Open Quickly and the sidebar filter read in one query on SQL Server and DuckDB files. (#3096 by @datlechin)
- Tables and views from every schema in the MCP `search_schema` tool when no schema is named. (#3048, #3097 by @datlechin)
- Sidebar filter on Oracle, Snowflake and BigQuery matching procedures, triggers and types only in schemas already read. (#3099 by @datlechin)
- Columns, indexes, foreign keys and row counts of the tables a query uses, sent with every AI query action. (#3104 by @datlechin)
- Selection or statement at the cursor, not the whole tab, sent by **Explain with AI** and **Optimize with AI**. (#3104 by @datlechin)
- Explain and Optimize with AI in the editor's context menu without a selection. (#3104 by @datlechin)
- Tables for the MCP `review_query` and `propose_indexes` prompts read from the SQL, up to 12, naming any not found. (#3104 by @datlechin)
- The table grid's filter bar in data file windows, with its 18 operators, typed comparisons and presets. (#3107 by @datlechin)
- ⌘F finds and ⇧⌘F toggles filters in data file windows, as in the table grid. (#3107 by @datlechin)
- Large data files opened, filtered, sorted and searched in the background, with progress and Cancel. (#3107 by @datlechin)
- `.json` and `.ndjson` files opened in the Data Files window rather than as a DuckDB connection. (#3107 by @datlechin)
- `$regex` and `$options` objects in MongoDB scripts and **Raw Filter** sent as operator documents, as in mongosh. (#3156 by @datlechin)
- Whole numbers past 2^53 and `-0` stored as doubles by the MongoDB shell, as mongosh stores them. (#3158 by @datlechin)
- Column type changes from the Structure tab confirmed under Safe Mode, like a dropped column. (#3161 by @datlechin)
- No structure sync script for MongoDB, whose fields are read from a sample of documents. (#3161 by @datlechin)

### Removed

- **Refresh from iCloud**, **Sync Now** and the toolbar sync button on iPhone and iPad. (#2980 by @datlechin)
- **Manage Groups**, the **Clear** button on **Recent**, and the **More** menu's tag filter on iPhone and iPad. (#2980 by @datlechin)
- Throughput readout in the toolbar; the connection switcher still shows it. (#3041 by @datlechin)
- Back, Forward, New Tab, Open Quickly, Add Row and Restore Previous Values from the default toolbar. (#3041 by @datlechin)
- Toolbar **Assistant** button; the trailing pane's own picker chooses between the inspector and the assistant. (#3041 by @datlechin)
- CSV Inspector plugin; the Data Files window took its place. (#3107 by @datlechin)

### Fixed

- Pre-connect script failures sometimes reported without the script's own error message. (#3133 by @datlechin)
- Failed MongoDB statements, including writes the server rejected, reported as successful with an empty result. (#3139 by @datlechin)
- MongoDB **Write Concern** setting ignored by every write except inserts, data grid saves included. (#3151 by @datlechin)
- `writeConcern` option ignored by MongoDB shell writes, and `ordered` by `insertMany`. (#3151 by @datlechin)
- `remove(filter, {justOne: true})` in the MongoDB shell deleting every matching document. (#3151 by @datlechin)
- MongoDB write that stopped part-way reported without saying documents had already changed. (#3151 by @datlechin)
- Empty error message when a MongoDB `insertMany` stopped at an oversized document. (#3151 by @datlechin)
- Save reporting success after leaving out an edit it could not write, such as a new MongoDB document left empty. (#3132, #3149 by @datlechin)
- Binary fields missing from duplicated or pasted MongoDB rows. (#3132, #3159 by @datlechin)
- Undo of a MongoDB delete refused when the document held binary data. (#3132, #3159 by @datlechin)
- Binary field deleted when editing a MongoDB binary cell. (#3132, #3159 by @datlechin)
- Error saving a new MongoDB row with every cell empty. (#3132, #3159 by @datlechin)
- **Set DEFAULT** on a MongoDB field storing the text `__DEFAULT__`. (#3132, #3159 by @datlechin)
- Edits to MongoDB fields named with a dot, a leading `$` or `__proto__` changing another field or nothing. (#3132, #3159 by @datlechin)
- Nested MongoDB values shown with sorted keys, and saved with ObjectIds, dates and numbers retyped. (#3132, #3159 by @datlechin)
- **Set NULL** on a MongoDB field deleting the field. (#3132, #3160 by @datlechin)
- Null fields dropped from duplicated, pasted or restored MongoDB documents. (#3132, #3160 by @datlechin)
- **Restore Previous Values** comparing the wrong MongoDB fields when a document lacks one. (#3132, #3160 by @datlechin)
- Row inspector accepting edits to a MongoDB `_id` or another read-only field that were never saved. (#3132, #3160 by @datlechin)
- `tablepro-mcp` crashing, or using a full CPU core, when its standard input, output or error was non-blocking. (#3137, #3142 by @datlechin)
- Server connections piling up while browsing many databases or schemas, and staying open after a failed connect. (#3103, #3106 by @datlechin)
- Variables declared in a SQL Server script lost after its first statement. (#3078, #3105 by @datlechin)
- Later SQL Server result sets shown under the first one's columns, or crashing the app. (#3105 by @datlechin)
- SQL Server errors raised inside a query shown as an empty or partial result. (#3105 by @datlechin)
- SQL Server connection refusing every query after a failed statement until it reconnected. (#3105 by @datlechin)
- `-1 row(s) affected` after SQL Server DDL. (#3105 by @datlechin)
- A quote, bracket or `?` in a comment breaking SQL Server query parameters. (#3105 by @datlechin)
- Edits made while an iCloud sync was running reverted by that sync and never uploaded. (#3102 by @datlechin)
- Saved queries unavailable until relaunch after their store failed to open once. (#3102 by @datlechin)
- SQL files saved as UTF-8 whatever their encoding, and non-UTF-8 ones not opening from Finder or **File > Open File…**. (#3102 by @datlechin)
- Unresponsive app while comparing large query plans. (#3102 by @datlechin)
- Slow definition diff in Compare & Sync for large tables. (#3102 by @datlechin)
- Autocomplete offering another schema's tables without their schema once that schema was completed or expanded. (#3070 by @datlechin)
- Stale column and MongoDB field suggestions when a refresh ran while they were loading. (#3094 by @datlechin)
- Autocomplete list that opened while typing ranked for an earlier prefix, such as `set` first for `sel`. (#3135 by @datlechin)
- Tables in an expanded Oracle or Snowflake schema missing from Open Quickly until the next refresh. (#3060 by @datlechin)
- Tables from the previous database listed under a schema after switching database on Snowflake or Trino. (#3095 by @datlechin)
- Hundreds of catalog queries from one keystroke in the sidebar filter on Oracle, Snowflake and BigQuery. (#3099 by @datlechin)
- Every schema a search had opened read again after each commit on Oracle, Snowflake and BigQuery. (#3099 by @datlechin)
- Schemas missing from Open Quickly on every reopen after one failed to load. (#3060 by @datlechin)
- Unexpanded schemas hidden by the sidebar filter in the Tree layout. (#3060 by @datlechin)
- Empty object sections opened as "No items" under every match while filtering the sidebar tree. (#3060 by @datlechin)
- **Drop View** offered in Recent for a sequence or materialized view opened from Open Quickly. (#3060 by @datlechin)
- Column default of NULL shown as Empty on MySQL and MariaDB, and a NULL default that never stuck. (#3058, #3067 by @datlechin)
- String column defaults misread on MariaDB 10.2.7 and later, and expression defaults on MariaDB 10.2.1 to 10.2.6. (#3067 by @datlechin)
- `ERROR 1064` editing a MySQL 8 column whose expression default holds a quoted string. (#3067 by @datlechin)
- `ERROR 1067` saving a column made NOT NULL while its default was NULL. (#3067 by @datlechin)
- NULL default on a MySQL `TEXT`, `BLOB`, `JSON` or `GEOMETRY` column saved as the expression `(NULL)`. (#3067 by @datlechin)
- Backslashes and line breaks mangled in MySQL defaults, comments, enums and passwords under `NO_BACKSLASH_ESCAPES`. (#3090 by @datlechin)
- Form feed in a MySQL comment, default or SQL export saved as the letter `f`. (#3090 by @datlechin)
- Saved query from iCloud dropped for good when a query on this Mac held its keyword. (#3087 by @datlechin)
- Unresponsive app and a dropped keystroke when typing in the row inspector's JSON field. (#3051, #3056 by @datlechin)
- Raw Oracle driver error in the schema switch failure dialog. (#3053, #3055 by @datlechin)
- Oracle health check closing a connection a statement was still running on. (#3053, #3055 by @datlechin)
- Oracle column defaults missing from the Structure tab. (#3089 by @datlechin)
- ORA-01442 when changing the default or type of a `NOT NULL` Oracle column. (#3089 by @datlechin)
- Oracle `VARCHAR2(n CHAR)` column turned into a byte length when only its nullability was edited. (#3089 by @datlechin)
- Global saved query inside a folder missing from every other connection. (#3045, #3052 by @datlechin)
- Edit Metadata deleting a linked SQL file's other `-- @key: value` header lines. (#3084 by @datlechin)
- Saved query and folder drawn nowhere when the folder holding it was gone. (#3052 by @datlechin)
- Keyword accepted for a global saved query while another connection already held it. (#3052 by @datlechin)
- Garbled name and ISO-8859-1 label on a UTF-8, UTF-16 or UTF-32 linked SQL file, and garbled big-endian UTF-32 files. (#3083 by @datlechin)
- Cleared keyword, folder or **Global** on a saved query or its folder never reaching another device. (#3052 by @datlechin)
- Renaming a folder putting back the scope another window had just set. (#3052 by @datlechin)
- No changed-on-disk notice for an SQL file outside a linked folder or replaced by an older copy, and Save overwriting it. (#3088 by @datlechin)
- Saved queries and their folders deleted at launch when their connection had not arrived from iCloud. (#3054 by @datlechin)
- Saved queries left naming a deleted folder on other devices after that folder was deleted. (#3054 by @datlechin)
- Unresponsive app when saving over a large SQL file that changed on disk. (#3085 by @datlechin)
- A keyword two linked SQL files both declared reaching a different file on each launch. (#3054 by @datlechin)
- A keyword a saved query shared with a global one reaching either query, depending on the connection. (#3054 by @datlechin)
- Silent failure moving a linked SQL file to the Trash, and an open tab recreating a deleted file on save. (#3088 by @datlechin)
- AI chat's saved query mentions missing a query saved earlier in the same session. (#3054 by @datlechin)
- **File > Import > Import Data…** importing every file as SQL. (#3047, #3050 by @datlechin)
- Saved query longer than 500,000 characters silently cut short when saved. (#3086 by @datlechin)
- A file the import panel dimmed still opening, and reaching the wrong importer. (#3050 by @datlechin)
- Materialized view opened from Open Quickly edited as a plain view. (#2522, #3063 by @datlechin)
- Materialized view rows editable in the data grid, then refused at Save. (#3072 by @datlechin)
- Index edits refused on a PGlite materialized view. (#3063 by @datlechin)
- Structure grid and inspector taking edits the object or engine refuses, such as a materialized view's Type. (#3063 by @datlechin)
- **Delete** and **Duplicate** in a structure row's menu doing nothing on an object that refuses them. (#3063 by @datlechin)
- **New Trigger** offered on a materialized view. (#3063 by @datlechin)
- Structure tab refusing every save on a SQLite, libSQL or Cloudflare D1 table with a column that has no declared type. (#3147 by @datlechin)
- Structure tab refusing to save a renamed or dropped primary key column. (#3147 by @datlechin)
- Structure saves that could lose data, and table rebuilds, confirmed twice, with an error shown after Cancel. (#3154 by @datlechin)
- Structure tab refusing to save an index or check constraint named like one deleted in the same save. (#3155 by @datlechin)
- Structure tab refusing every save on a SQLite table with two check constraints of one name. (#3155 by @datlechin)
- Primary key lost on MySQL and MariaDB when a save replaced the `PRIMARY` index row and changed a column. (#3155 by @datlechin)
- Structure tab save failing partway when index or check constraint renames swapped names or took a freed one. (#3155 by @datlechin)
- Clustered index lost on SQL Server when a duplicate of it replaced the original. (#3155 by @datlechin)
- Structure tab accepting a check constraint named like another in a different letter case. (#3155 by @datlechin)
- Compressed dump named `.GZ` rather than `.gz` reaching the parser still compressed. (#3050 by @datlechin)
- **SQL** offered as an import format on MongoDB. (#3050 by @datlechin)
- MongoDB views and `system.*` collections listed as ordinary collections. (#3150 by @datlechin)
- MongoDB compound index keys out of order, and hashed, text and geospatial indexes shown as B-tree. (#3150 by @datlechin)
- TTL, partial filter, collation and other index options missing from MongoDB DDL. (#3150 by @datlechin)
- Index options such as `wildcardProjection` and a 2d index's bounds dropped by `createIndex` in the MongoDB shell. (#3150 by @datlechin)
- `db.createView` missing from the MongoDB shell. (#3150 by @datlechin)
- `Double()` and `BSONRegExp()` undefined in the MongoDB shell although autocomplete offers them. (#3150 by @datlechin)
- `NumberDecimal("NaN")` and `NumberDecimal("Infinity")` refused by the MongoDB shell. (#3150 by @datlechin)
- Fields named `__proto__` dropped from documents a MongoDB script writes or reads. (#3150 by @datlechin)
- Error text after a carriage return or line separator left uncommented in Edit View Definition's fallback. (#3150 by @datlechin)
- Whole numbers from 2^63 up, such as `1e20`, refused by the MongoDB shell as a document MongoDB cannot read. (#3158 by @datlechin)
- `NumberLong` given a number past 2^53 storing a different integer in the MongoDB shell. (#3158 by @datlechin)
- Wrong values stored by `NumberInt` and `Timestamp` in the MongoDB shell, such as 12 for `NumberInt("12abc")`. (#3158 by @datlechin)
- `Int32`, `Long`, `Decimal128` and `Timestamp({ t, i })` missing from the MongoDB shell although autocomplete offers them. (#3158 by @datlechin)
- MongoDB scripts stopping on a stored decimal `NaN` or a regular expression JavaScript cannot compile. (#3158 by @datlechin)
- Regular expressions changed when a MongoDB script writes back a document it read. (#3158 by @datlechin)
- Capped MongoDB collection size shown as 0 in DDL. (#3150 by @datlechin)
- **Save** permanently dim on a Custom provider for an OpenAI-compatible server that wants no API key. (#3043 by @datlechin)
- Model list not reloading when the API key changes, leaving the picker empty with no way to retry. (#3043 by @datlechin)
- Empty model picker, with nothing said, for a local or OpenAI-compatible server answering 200 with an unexpected shape. (#3043 by @datlechin)
- No caution when an API key is sent unencrypted over `http` to another machine. (#3043 by @datlechin)
- No Base URL reaching an OpenAI-compatible server whose version segment is not `/v1`, such as Z.ai's `/v4`. (#3040, #3042 by @datlechin)
- Doubled version segment on Claude, OpenAI, xAI and Gemini when the Base URL already carried one. (#3042 by @datlechin)
- **Connection successful** on a custom provider whose Base URL answered 404. (#3042 by @datlechin)
- "unsupported URL" instead of TablePro's own message when the Base URL had no `https://`. (#3042 by @datlechin)
- Claude and Gemini filling the model picker from a built-in list when the server had rejected the request. (#3042 by @datlechin)
- A wrong Base URL reported as **Model not found**. (#3042 by @datlechin)
- Editing a saved provider in Settings replacing the transport of a conversation already streaming through it. (#3042 by @datlechin)
- **Save Changes** and ⌘S dim on a Users & Roles tab with staged changes. (#3041 by @datlechin)
- A deleted connection's inspector and assistant choice left behind, and inherited by a new connection with its id. (#3041 by @datlechin)
- **Show Results** enabled on tabs that have no results pane. (#3041 by @datlechin)
- **Restore Previous Values…** missing from **Settings > Keyboard**, with no shortcut to bind. (#3041 by @datlechin)
- Toolbar **History** button enabled over a window that never connected. (#3041 by @datlechin)
- Toolbar **Inspector** button dim on macOS 13 over a pane left open when the connection dropped. (#3041 by @datlechin)
- **Auto-show inspector on row select** replacing the Assistant you left the pane on. (#3041 by @datlechin)
- Current conversation in the Assistant's history not announced by VoiceOver. (#3041 by @datlechin)
- Lines an AI walkthrough step highlighted staying highlighted for good when switched away from before they cleared. (#3041 by @datlechin)
- Titlebar file icon left over from a query tab the window was no longer showing. (#3041 by @datlechin)
- No tooltip on the Inspector's **Choose Type** and **Choose Value** buttons. (#3041 by @datlechin)
- A column resized moments before its table was dropped saving the layout back over the clear. (#3033 by @datlechin)
- A connection left pointing at a database that was dropped. (#3033 by @datlechin)
- A dropped table's saved filters, layout, highlight rules, value formats and label columns applied to its namesake. (#3029 by @datlechin)
- Database switcher, Safe Mode badge and multi-select actions missing from the side bar on iPhone Duo. (#3035 by @datlechin)
- Sort, Filter, More, Insert Row, Share, Edit and Add Tag missing from the side bar on iPhone Duo. (#3035 by @datlechin)
- Safe Mode badge with no accessibility label. (#3035 by @datlechin)
- Keyboard bar separator measured against the main screen instead of the display the editor is on. (#3035 by @datlechin)
- A dropped database or schema leaving every one of its tables' saved settings behind. (#3029 by @datlechin)
- Favorites rows left behind by a dropped table, schema or database. (#3029 by @datlechin)
- **Highlight Rules** column and operator pull-downs snapping back, leaving every rule on **equals** and its first column. (#3015, #3027 by @datlechin)
- Lines of a multi-line value run together in the cell menu's **Highlight** titles. (#3101 by @datlechin)
- Favorite queries missing from the sidebar Favorites tab on the first switch to it. (#3016, #3028 by @datlechin)
- Favorites list silently dropping rows during a burst of iCloud favorites updates. (#3028 by @datlechin)
- A favorite moved out of **Global** still listed, and its keyword still expanding, in every other connection. (#3030 by @datlechin)
- **No Favorites** shown over a Team Library search miss, or when the only favorite tables are in another database. (#3030 by @datlechin)
- A typed but unapplied filter row counted as applied, reported in the status bar and run on the next page turn. (#3006, #3026 by @datlechin)
- Filter rows typed and never applied lost on closing the tab. (#3006, #3026 by @datlechin)
- Saved filters lost on the next tab switch for every restored table tab but the selected one. (#3006, #3026 by @datlechin)
- Cancelling the unsaved-changes alert on **Apply** leaving the filter applied and saved over rows it never ran. (#3006, #3026 by @datlechin)
- **Clear** deleting a table's saved filter rows along with the query they were running. (#3006, #3026 by @datlechin)
- A highlight rule re-picked from the cell menu jumping to the top and taking rows another rule was coloring. (#3031 by @datlechin)
- Picking the color a highlight rule already has deleting the rule. (#3031 by @datlechin)
- The cell menu offering a switched-off highlight rule's color as the one in force. (#3031 by @datlechin)
- An unfinished highlight rule kept on the table you started it from when you switch tab before typing a value. (#3031 by @datlechin)
- A valid regular expression longer than 10,000 characters refused and reported as invalid. (#3031 by @datlechin)
- A highlight rule's **between** second value field drawn past the edge of the popover on a long column name. (#3026 by @datlechin)
- A highlight rule counted as active when its regular expression will not compile, matching nothing without saying so. (#3026 by @datlechin)
- Claude Agent listed as **Not configured** in Settings > AI however the CLI was signed in. (#3021 by @datlechin)
- etcd connections failing with `Unexpected HTTP 400 from v3/maintenance/status` once authentication is enabled. (#2994, #3011 by @datlechin)
- `DESCRIBE TOPIC` and `CONSUME` failing on a multi-broker Kafka cluster with `this broker no longer leads the partition`. (#2993, #3023 by @datlechin)
- Kafka `SHOW GROUPS` listing only the groups the bootstrap broker coordinates, and reporting success. (#3023 by @datlechin)
- Kafka `DESCRIBE GROUP` failing with `this broker does not coordinate that group`. (#3023 by @datlechin)
- Kafka `DESCRIBE GROUP` on a group that does not exist returning an empty table. (#3023 by @datlechin)
- Kafka `CONSUME ... FROM NEWEST` returning the oldest messages of its window on a topic with more than one partition. (#3023 by @datlechin)
- Empty second page when paging a Kafka topic from the newest messages. (#3023 by @datlechin)
- Kafka sidebar row counts and `DESCRIBE TOPIC` reporting zero for a partition whose broker could not be reached. (#3023 by @datlechin)
- Backslashes dropped from a Kafka `PRODUCE` value, and a value able to close its own quotes and set the partition. (#3023 by @datlechin)
- Kafka `CONSUME ... PARTITION` silently ignoring a partition the topic does not have, or one that is not a number. (#3023 by @datlechin)
- Kafka `SHOW TOPICS INTERNAL` and `DESCRIBE TOPIC "a" "b"` discarding the tokens they cannot use. (#3023 by @datlechin)
- Kafka `SHOW BROKERS` and `SHOW CLUSTER` naming a different broker as the controller on each run of a KRaft cluster. (#3023 by @datlechin)
- A cancelled Kafka statement leaving every later one failing with `Not connected to the Kafka cluster`. (#3023 by @datlechin)
- A Kafka connection dialled twice at once when two requests needed the same broker. (#3023 by @datlechin)
- `two requests overlapped on one Kafka connection` when the health check ran during a long statement. (#3023 by @datlechin)
- etcd connections carrying a username refusing a server that has authentication disabled. (#3011 by @datlechin)
- Raw JSON shown instead of etcd's own message when a username or password is wrong. (#3011 by @datlechin)
- etcd connections reported as unreachable every 30 seconds for a user without the root role. (#3011 by @datlechin)
- An etcd `watch` returning no events instead of an error when the session is not authenticated. (#3011 by @datlechin)
- `The request timed out` from an etcd `watch --timeout` above 60 seconds. (#3011 by @datlechin)
- Stop in an etcd tab cancelling an unrelated request and leaving the running one alone. (#3011 by @datlechin)
- Crash from an etcd `watch --timeout` with a negative or out-of-range value. (#3011 by @datlechin)
- Colored highlight on the AI chat input painting over a window that is not key. (#3010 by @datlechin)
- Colored highlight on the AI chat input ignoring Reduce Transparency and Increase Contrast. (#3010 by @datlechin)
- AI chat input focus crossfade playing against Reduce Motion. (#3010 by @datlechin)
- Sync status and the assistant's scroll-to-bottom button animating against Reduce Motion. (#3020 by @datlechin)
- Pulsing toolbar symbols left dimmed instead of still under Reduce Motion. (#3020 by @datlechin)
- Foreign key label picker animating open and closed against Reduce Motion. (#3020 by @datlechin)
- AI chat input announced with no name by VoiceOver. (#3010 by @datlechin)
- Assistant pane left with a transcript, no composer and no explanation after the active AI provider is removed. (#3018 by @datlechin)
- Identical unlabelled **Run** buttons announced for every tool call in a turn that proposes several. (#3018 by @datlechin)
- Images silently dropped from a multi-file drop on the AI chat input when only some of them failed. (#3018 by @datlechin)
- An unreadable image file pasted into the AI chat input inserting its path as text. (#3018 by @datlechin)
- Oracle PL/SQL blocks split at their inner semicolons and sent as fragments, failing with PLS-00103. (#2984, #2988 by @datlechin)
- Oracle procedures, packages and triggers created from the editor stored INVALID while the run reported success. (#2988 by @datlechin)
- SQL*Plus `/` lines, `q'[…]'` literals and backslashes in strings misread in Oracle scripts. (#2988 by @datlechin)
- `:NEW` and `:OLD` in an Oracle trigger body opening the parameter panel. (#2988 by @datlechin)
- 1 row affected reported for every Oracle PL/SQL block. (#2988 by @datlechin)
- Crash when an Oracle query timed out or was cancelled while its rows were loading. (#3000 by @datlechin)
- Empty results with no error after about 300 failed Oracle statements on one connection. (#3000 by @datlechin)
- Oracle 23ai connections hanging on a schema switch or any `ALTER SESSION`. (#3000 by @datlechin)
- Oracle statements run outside a transaction never committed, on Mac and on iPhone and iPad. (#3001 by @datlechin)
- Oracle table and database metadata failing to load from a size query on `ALL_SEGMENTS`, a view Oracle does not have. (#2999 by @datlechin)
- Memory held for every connection an SSH tunnel served, and its listening socket closed while it was still accepting. (#3012 by @datlechin)
- SSH tunnel stalling part-way through a result when two connections share one session, on iPhone and iPad. (#3012 by @datlechin)
- Slow SSH tunnel throughput while a channel has bytes queued behind it. (#3012 by @datlechin)
- Cancel ignored during an SSH connect on iPhone and iPad. (#3012 by @datlechin)
- Sockets to the SSH server left open after a failed SSH connect on iPhone and iPad. (#3012 by @datlechin)
- No more than a dozen SSH tunnels connecting at a time on iPhone and iPad. (#3012 by @datlechin)
- SSH tunnels on iPhone and iPad spinning on a closed connection instead of ending. (#3012 by @datlechin)
- Up to 150 seconds before an SSH forward that cannot open gives up, on iPhone and iPad. (#3012 by @datlechin)
- MySQL procedures with a `CASE` statement swallowing the statements after them in the editor. (#2988 by @datlechin)
- Icon-only buttons silent to VoiceOver in the grid, inspector, find bar, filter bar, structure, dashboard and settings. (#2969 by @datlechin)
- Status icons silent to VoiceOver, shown only as a symbol and colour, in the AWS and app import steps and plugin lists. (#2974 by @datlechin)
- Foreign key picker rows that could only be chosen with a mouse. (#2969 by @datlechin)
- No label and no working search in the foreign key picker on a SQLite table whose columns are declared without a type. (#3022 by @datlechin)
- SQLite `REFERENCES parent` foreign keys with no column list shown pointing at a column the parent does not have. (#3019 by @datlechin)
- Preview Referenced Row on iPhone and iPad letting a value holding a backslash reach the server as SQL. (#2996, #3017 by @datlechin)
- The referenced key column offered as a label in the foreign key picker, where choosing it showed no label at all. (#3009 by @datlechin)
- Foreign key picker reporting no matching rows for a term none of its columns could be searched for. (#3009 by @datlechin)
- No spoken sort direction on Query Plan columns. (#2969 by @datlechin)
- No columns, indexes or foreign keys listed for a MySQL server that answers `information_schema` with nothing or an error. (#2962 by @datlechin)
- Composite foreign key columns listed out of order on MariaDB. (#2962 by @datlechin)
- Export dialog listing no tables for a MySQL server behind a proxy, and not opening on Kafka, Cassandra and Teradata. (#2962 by @datlechin)
- ClickHouse object lists showing the connection's own database under every other database's name. (#2962 by @datlechin)
- MySQL `SELECT ... INTO @var`, `INTO OUTFILE` and `INTO DUMPFILE` shown as an error or an empty grid of another table. (#2962 by @datlechin)
- Schema sync scripts offering to drop the indexes and foreign keys of a table whose structure could not be read. (#2962 by @datlechin)
- Schema sync scripts offering to drop a table the comparison could not read, as if the source no longer had it. (#2962 by @datlechin)
- Truncate offered on MariaDB sequences, and on system-versioned tables on Mac. (#2962 by @datlechin)
- MariaDB sequences, and OceanBase external, system and virtual tables, listed as ordinary tables. (#2962 by @datlechin)
- Duplicate row for a MariaDB table that a temporary table of the same name shadows. (#2962 by @datlechin)
- Partitioned tables and MariaDB sequences missing from the Backup Dump object list. (#2962 by @datlechin)
- Partitioned tables missing from the import table picker. (#2962 by @datlechin)
- PostgreSQL backup of a partitioned table writing an empty table. (#2962 by @datlechin)
- System views, sequences and external tables listed as ordinary tables on iPhone and iPad. (#2962 by @datlechin)
- PostgreSQL column types shown without their length, precision, enum name or domain name. (#2959 by @datlechin)
- Compare & Sync missing a PostgreSQL column's length, precision or type change. (#2959 by @datlechin)
- Compare & Sync missing a MySQL or MariaDB fractional seconds, enum label or precision change. (#2959 by @datlechin)
- MySQL and MariaDB integer display width changes held back by Compare & Sync as data loss. (#2959 by @datlechin)
- iCloud sync stopping for good once 250 records were waiting to upload. (#2956 by @datlechin)
- Cassandra `date` values reading as a Buddhist or Japanese year in the grid, on the clipboard and in exports. (#2956 by @datlechin)
- Menu rows that only a colour or a glyph tells apart reading as identical on macOS 27. (#2956 by @datlechin)
- A UI test run writing sync bookkeeping into the real defaults instead of its sandbox. (#2956 by @datlechin)
- Extra layout measurement on every sidebar, inspector, outline and field-list row. (#2956 by @datlechin)
- Cut, Copy and Paste in the SQL editor's context menu were English in every language. (#2961 by @datlechin)
- A statement count on a review sheet reading "1 statements". (#2961 by @datlechin)
- Crash when a model proposed two tool calls carrying the same id in one turn. (#2384 by @J2TeamNNL)
- Another connection's chat history appeared in a second connection's assistant, and could be deleted from there. (#2384 by @J2TeamNNL)
- Two conversations on one Copilot configuration were answered with each other's context. (#2384 by @J2TeamNNL)
- The sidebar toggle announced its SF Symbol names to VoiceOver instead of Tables and Favorites. (#2384 by @J2TeamNNL)
- Choosing Tables or Favorites from the toolbar's overflow menu did nothing. (#2384 by @J2TeamNNL)
- The Inspector toolbar button was permanently dimmed on macOS 13. (#2384 by @J2TeamNNL)
- A connection's status on the welcome window stopped updating once the window was open. (#2384 by @J2TeamNNL)
- The Compare & Sync licence notice froze the app instead of opening as a sheet. (#2384 by @J2TeamNNL)
- `VACUUM`, `CREATE INDEX CONCURRENTLY`, `SET sql_log_bin` and `PRAGMA foreign_keys` failing or ignored in a batch. (#2971 by @datlechin)
- A batch committing, discarding or aborting a transaction already open on the connection. (#2971 by @datlechin)
- Grid saves, structure changes and a Users & Roles apply committing a transaction already open on the connection. (#2971 by @datlechin)
- Stopping a multi-statement run committing the batch anyway, or leaving its transaction open on the connection. (#2971 by @datlechin)
- A lost connection during a commit reported as a clean rollback. (#2971 by @datlechin)
- Query in one tab cancelled and rolled back when another tab or window on the connection starts or stops a query. (#2971 by @datlechin)
- Stop on MySQL 5.5, 5.6 or MariaDB 5.5 interrupting the next statement on the connection. (#2971 by @datlechin)
- `QUEUED` results and hidden command errors when running several Redis commands or saving Redis grid edits. (#2971 by @datlechin)
- Query timeout ignored on MySQL before 5.7.8 and MariaDB before 10.1.1. (#2971 by @datlechin)
- MySQL query run a second time, and left running on the server, after the connection timed out. (#2971 by @datlechin)
- Empty error when a parameterized MySQL query timed out. (#2971 by @datlechin)
- Check constraints reported as added on MySQL before 8.0.16 and MariaDB before 10.2.1, which discard them. (#2971 by @datlechin)
- `Unknown table 'CHECK_CONSTRAINTS'` opening a table's structure on MariaDB 10.2 before 10.2.22 and 10.3 before 10.3.10. (#2971 by @datlechin)
- Syntax error removing a check constraint on MySQL 8.0.16 to 8.0.18. (#2971 by @datlechin)
- Syntax error setting a password or connection limit in Users & Roles on MySQL before 5.7.6 and MariaDB before 10.2. (#2971 by @datlechin)
- Passwordless account created when a new user's connection limit was set before saving. (#2971 by @datlechin)
- Connection held as "session settings changed" after a `SET PASSWORD`. (#2971 by @datlechin)
- iPhone and iPad row edits refused by MySQL, MariaDB, PostgreSQL or Redshift servers that start sessions read-only. (#2971 by @datlechin)
- Copying objects into a connection that already has a transaction open committing it. (#2971 by @datlechin)
- Replace-copy into a remote libSQL target failing at `BEGIN`. (#2971 by @datlechin)
- iOS edits uploaded to iCloud after iCloud Sync was turned off. (#2980 by @datlechin)
- iOS text left in English for Korean, Vietnamese, Simplified Chinese and Traditional Chinese. (#2980 by @datlechin)
- iOS connections overwritten by the next edit after the saved library failed to load. (#2980 by @datlechin)
- A `.tablepro` file or link closing a half-filled form on iPhone and iPad. (#2980 by @datlechin)
- Links to a table opening only its connection on iPhone and iPad. (#2980 by @datlechin)
- Face ID symbol on the unlock button of Touch ID and Optic ID devices. (#2980 by @datlechin)
- Empty icon tiles for Snowflake, Beancount, SurrealDB and Kafka connections on iPhone and iPad. (#2980 by @datlechin)
- iOS edit mode left on after deleting every connection. (#2980 by @datlechin)
- Two rename fields when renaming a favorite on iPhone and iPad. (#2980 by @datlechin)
- Connection names cut off at large text sizes on iPhone and iPad. (#2980 by @datlechin)
- `Cmd+W` closing the whole connection instead of the current tab until something in the window was clicked. (#2981 by @datlechin)
- **Reset Sample Database** leaving the old Chinook copy's journal files beside the fresh one. (#2985 by @datlechin)
- iPhone and iPad edits undoing changes synced while the form was open, and dropping SSH jump hosts set on the Mac. (#2986 by @datlechin)
- Edits on iPhone and iPad closing as if saved after the connection, group or tag changed or was deleted on another device. (#2986 by @datlechin)
- iCloud sync failing on iPhone and iPad after signing in to a different Apple Account. (#2986 by @datlechin)
- SQLite and DuckDB connections on iPhone and iPad losing their file after a restore, or opening an empty database. (#2986 by @datlechin)
- Table page arrows and row arrows hidden under the tab bar on iPhone and iPad with iOS 26 and later. (#2986 by @datlechin)
- App unresponsive while a connection file is encrypted or decrypted with a passphrase. (#2986 by @datlechin)
- Unsaved changes in the connection, group, tag and row forms discarded without asking on iPhone and iPad. (#2986 by @datlechin)
- Open connection on iPhone and iPad jumping back to the table list after a rename, reorder or synced change. (#2986 by @datlechin)
- Deleted connections still showing in Spotlight, Siri, Shortcuts and Handoff on iPhone and iPad. (#2986 by @datlechin)
- No confirmation before deleting a tag on iPhone and iPad. (#2986 by @datlechin)
- Picking an SSH key file on iPhone and iPad replacing another connection's key file of the same name. (#2986 by @datlechin)
- Table page range shown in English in every language on iPhone and iPad. (#2987 by @datlechin)
- Host key and Microsoft Entra prompts on iPhone and iPad closing by themselves, leaving the connection on Connecting. (#3002 by @datlechin)
- Every later connect to a connection on iPhone and iPad hanging for good once its SSH tunnel dropped. (#3013 by @datlechin)
- Connection errors on iPhone and iPad given a title and advice picked from words in the message. (#3013 by @datlechin)
- Oracle `CALL` triggers failing to sync or copy, after the target's copy had already been dropped. (#2997 by @datlechin)
- Oracle trigger `WHEN` clauses and disabled state lost when synced, copied or exported. (#2997 by @datlechin)
- Oracle triggers synced into another schema created back in the source schema. (#2997 by @datlechin)
- Oracle table with an index failing to sync or copy with ORA-03405. (#2997 by @datlechin)
- Oracle object lost when a sync or copy replacing it failed. (#2997 by @datlechin)
- Saved Compare & Sync scripts that SQL*Plus, DISQL, the mysql client or SQL Server tools could not run. (#2997 by @datlechin)
- Oracle, Dameng and MySQL SQL dumps whose routines and triggers the engine's own client could not restore. (#2997 by @datlechin)
- Compare & Sync showing an Oracle unit missing the `;` after its `END` as identical. (#2997 by @datlechin)
- Compare & Sync scripting a `DROP` with no `CREATE` for a view, routine or trigger whose definition it could not read. (#3069 by @datlechin)
- Compare & Sync offering to drop every target procedure, function or trigger when the source's list could not be read. (#3069 by @datlechin)
- DuckDB macro dropped and not recreated by a Compare & Sync replace. (#3069 by @datlechin)
- Copy To giving no reason for a view, routine or trigger whose definition could not be read. (#3069 by @datlechin)
- Copy To skipping a view, routine or trigger with a comment above its `CREATE`. (#3069 by @datlechin)
- Materialized view indexes ignored by Compare & Sync, and lost when it or Copy To recreated the view. (#3079 by @datlechin)
- SSH jump hosts dropped from a connection synced to iPhone and iPad, and that connection then skipped on the way back. (#3014 by @datlechin)
- An SSH tunnel pinned to port 22, and its auth method read back as Password, after a round trip through iPhone and iPad. (#3014 by @datlechin)
- Redis database list failing on servers that refuse `CONFIG` or `INFO`, such as AWS ElastiCache and Azure Cache for Redis. (#3036, #3038 by @datlechin)
- Empty tab after clicking a Redis database the server refuses to switch to. (#3038 by @datlechin)
- No wrong-mode error when a Standalone Redis connection points at a Valkey 8 or later Sentinel or cluster node. (#3038 by @datlechin)
- Redis `MULTI` blocks aborted, or padded with extra replies, by the sidebar, the key browser and the connection check. (#3038 by @datlechin)
- A Redis `MULTI` block or `WATCH` lost without notice when the connection dropped. (#3038 by @datlechin)
- Redis row counts, statistics, DDL preview, export, grid edits and key tree using the session's database, not the row's. (#3039 by @datlechin)
- Refreshing a Redis database tab after a refused switch showing another database's keys. (#3038 by @datlechin)
- Redis key grid showing type UNKNOWN, TTL -1 and empty collections for keys an ACL user cannot read. (#3038 by @datlechin)
- Redis Cluster writes and key counts reported as complete when a shard refused them, and `SCRIPT EXISTS` answering 0. (#3039 by @datlechin)
- Database Index in the Redis connection form stopping at 15. (#3038 by @datlechin)
- Empty Redis key list when the server refuses the key scan or a `MULTI` block is open, on Mac, iPhone and iPad. (#3038 by @datlechin)
- Explain Query failing on Redis with a `DEBUG` command error, and enabled for databases with no query plan. (#3038 by @datlechin)
- Redis commands losing arguments such as `SCAN … TYPE` or `FLUSHDB ASYNC`, and valid `XGROUP` or `OBJECT` refused. (#3039 by @datlechin)
- Redis Cluster running `FUNCTION LOAD`, `ACL SETUSER`, `CONFIG REWRITE` and other subcommands on a single node. (#3039 by @datlechin)
- Redis connections whose database is written `db4` opening database 0 on the Mac. (#3039 by @datlechin)
- Negative or non-numeric database index in a Redis connection URL accepted without an error. (#3039 by @datlechin)
- Redis command errors on iPhone and iPad reported as a successful result. (#3039 by @datlechin)
- Redis keys listed twice on iPhone and iPad. (#3039 by @datlechin)
- Redis keys on iPhone and iPad failing to open with `ERR wrong number of arguments for 'select' command`. (#3039 by @datlechin)
- Redis permission errors on iPhone and iPad reported as a failed sign-in. (#3039 by @datlechin)
- Run and Explain Query in the Query menu enabled for an editor holding only whitespace. (#3039 by @datlechin)
- `explain_query` sending an invented `EXPLAIN` to databases without one, and an estimate when `analyze` was asked for. (#3039 by @datlechin)
- Explain on Redshift failing on PostgreSQL's `FORMAT JSON` and `ANALYZE` options. (#3039 by @datlechin)
- Decimal points and minus signs accepted in DuckDB Port and BigQuery Max Bytes Billed. (#3039 by @datlechin)
- Wrong Redis database in the toolbar of a second window opened on the same connection. (#3039 by @datlechin)
- Backup Dump failing with `unknown variable 'ssl-mode=PREFERRED'` when the `mysqldump` on `PATH` is MariaDB's. (#3046, #3049 by @datlechin)
- Verify CA and Verify Identity connections unable to back up or restore on MySQL, MariaDB and PostgreSQL. (#3049 by @datlechin)
- Partial MySQL dump of a MariaDB or MySQL 5.7 server, from the column statistics `mysqldump` 8 reads. (#3049 by @datlechin)
- A database whose name starts with a dash backed up as a different database, reported as a success. (#3049 by @datlechin)
- Cancel ignored while TablePro was locating the backup tool, and the dump running anyway. (#3049 by @datlechin)
- Destination folder and the first database reading as one path in the backup result sheet. (#3046, #3049 by @datlechin)
- Only the last line of a failed backup's error shown, which on `pg_dump` is the hint rather than the cause. (#3049 by @datlechin)
- Backup failure reported as an exit code alone when the tool wrote its message and exited at once. (#3049 by @datlechin)
- DynamoDB edits saving numbers, booleans, maps and sets as strings. (#3077 by @datlechin)
- DynamoDB binary, map and long-text edits lost or saved as a fragment, and **Set NULL** leaving a NULL attribute. (#3077 by @datlechin)
- Duplicated DynamoDB row saved with `__DEFAULT__` as its key. (#3077 by @datlechin)
- Nine DynamoDB filter operators matching nothing, and an OR filter dropping other partitions' items. (#3077 by @datlechin)
- DynamoDB column sort ignored, and each page re-reading every page before it. (#3077 by @datlechin)
- DynamoDB **Count Exactly** never finishing. (#3077 by @datlechin)
- DynamoDB export dropping attributes first seen after the first page. (#3077 by @datlechin)
- DynamoDB PartiQL result cut to its first 1 MB. (#3077 by @datlechin)
- DynamoDB **Stop** cancelling the wrong request, and throttled requests failing instead of retrying. (#3077 by @datlechin)
- AWS SSO sign-in prompt never shown for DynamoDB. (#3077 by @datlechin)
- DynamoDB connections to China and European Sovereign Cloud regions failing. (#3077 by @datlechin)
- DynamoDB connection sampling every table on connect. (#3077 by @datlechin)
- Imported DynamoDB connection losing its AWS Region. (#3077 by @datlechin)
- Failed **Count Exactly** showing no error. (#3077 by @datlechin)
- PostgreSQL export and column reorder script failing on an index a failed `CREATE INDEX CONCURRENTLY` left behind. (#3075 by @datlechin)
- PostgreSQL export and column reorder script failing on a foreign key that references a unique index. (#3075 by @datlechin)
- PostgreSQL exclusion constraints missing from exports and the DDL tab. (#3075 by @datlechin)
- PostgreSQL column reorder script dropping an index named like one of the table's check constraints. (#3075 by @datlechin)
- Invalid PostgreSQL index recreated on the target by Compare & Sync and **Copy To**. (#3075 by @datlechin)
- Expression key parts missing from SQLite, libSQL, Cloudflare D1, MySQL and DuckDB indexes. (#3080 by @datlechin)
- Condition missing from SQLite, libSQL and Cloudflare D1 partial indexes. (#3080 by @datlechin)
- Descending MySQL index keys recreated ascending by a rename. (#3080 by @datlechin)
- MySQL index dropped when the index replacing it failed to create. (#3080 by @datlechin)
- Indent and Outdent named the wrong way round for Command-[ and Command-] in Settings > Keyboard. (#3065 by @datlechin)
- Table, routine or type missing from the sidebar or Open Quickly when a period in its quoted name matched another's. (#3068 by @datlechin)
- Show Previous Tab and Show Next Tab listed twice in the Window menu. (#3061 by @datlechin)
- Control-Tab and Control-Shift-Tab indenting a multi-line selection in the SQL editor. (#3061 by @datlechin)
- Shift-Tab and Control-Tab accepting an inline AI suggestion instead of outdenting or reaching the menu. (#3061 by @datlechin)
- Closing a background tab with unsaved work landing on its neighbour instead of the tab you were on. (#3073 by @datlechin)
- Show Previous Tab, Show Next Tab and Select Tab 1 to 9 enabled in Agent mode and with no tab to go to. (#3073 by @datlechin)
- Row data of a window's first connection kept in memory after switching to another connection. (#3073 by @datlechin)
- Query picked from Open Quickly's Recent list dropping out of it once the query ran again. (#3082 by @datlechin)
- Table opened in one database shown in Open Quickly's Recent in every other database, and opened there. (#3082 by @datlechin)
- Open Quickly's Recent split between the Connections scope and the other scopes, each showing about half. (#3082 by @datlechin)
- MySQL and MariaDB column defaults on iPhone and iPad missing for DEFAULT NULL, and string defaults shown unquoted. (#3091 by @datlechin)
- Structure and Create Table SQL Preview disagreeing with Save on the schema, primary key name or a SQLite foreign key. (#3071 by @datlechin)
- Row import creating its new table in another schema than its rows, and PGlite primary key changes failing to save. (#3071 by @datlechin)
- PostgreSQL materialized views missing on iPhone and iPad, and wrong index columns, types and predicates in Structure. (#3074 by @datlechin)
- Truncate and Drop Table offered on PostgreSQL foreign tables on iPhone and iPad. (#3074 by @datlechin)
- **Apply to Editor** replacing the whole query tab with one rewritten statement. (#3104 by @datlechin)
- AI schema context describing the sidebar's database instead of the query tab's. (#3104 by @datlechin)
- The query and results of another tab sent as context with an AI query action. (#3104 by @datlechin)
- `/fix` sending the result grid in place of the query's error. (#3104 by @datlechin)
- AI query commands enabled on a connection whose AI access is **Never**. (#3104 by @datlechin)
- The chat message after a declined AI request answered as a SQL rewrite. (#3104 by @datlechin)
- Rows merged on save when a CSV file did not end with a line break. (#3107 by @datlechin)
- Rows saved empty when a value held a character the file's encoding cannot store. (#3107 by @datlechin)
- Column names added in the CSV inspector dropped on save. (#3107 by @datlechin)
- UTF-16 CSV files read as garbage, and saving them corrupting the file. (#3107 by @datlechin)
- `.tsv` files opened as comma-separated, and **Save As** TSV writing commas. (#3107 by @datlechin)
- Edits and deletes under a filter or sort landing on a different row. (#3107 by @datlechin)
- Filters and sorts pointing at the wrong column after a column was inserted or deleted. (#3107 by @datlechin)
- Fields past the first row's column count hidden, and dropped by undo. (#3107 by @datlechin)
- Delimiter guessed differently on each open when two delimiters tied. (#3107 by @datlechin)
- **Reload** in the CSV inspector showing the file as first opened. (#3107 by @datlechin)
- Renaming a column in a file without a header row doing nothing. (#3107 by @datlechin)
- Values such as `NaN`, `inf` and `0x1F` read as numbers, breaking sort. (#3107 by @datlechin)
- Grid commands enabled in the CSV inspector that did nothing. (#3107 by @datlechin)
- Changing a filter or sort leaving the CSV inspector on a later page. (#3107 by @datlechin)
- CSV inspector windows always opening as tabs, ignoring the system's tab setting. (#3107 by @datlechin)
- SQL Server Verify CA refusing a certificate that does not name the host. (#3109 by @datlechin)
- SQL Server login failing without a reason for a password longer than 128 bytes. (#3109 by @datlechin)
- SQL Server connection that never answered again after Stop was pressed during a query. (#3108 by @datlechin)
- SQL Server query cut at the row limit left running on the server, holding its locks and stalling the next query. (#3108 by @datlechin)
- SQL Server statement that kept running on the server, and committed, after Disconnect. (#3112 by @datlechin)
- SQL Server `MERGE` refused with Msg 10713 when run alone or as the last statement of a script. (#3115 by @datlechin)
- Column sort re-running every statement in the editor for a result with query parameters or after Fetch All. (#3114 by @datlechin)
- Format SQL, Fold and Save as Favorite shown dimmed in the query editor's context menu. (#3117 by @datlechin)
- Format SQL and Save as Favorite in the editor's context menu acting on the right-clicked word alone. (#3117 by @datlechin)
- Explain, Optimize and Fix with AI cancelling a reply the assistant was still writing. (#3117 by @datlechin)
- AI chat unable to send again after a message too large to send, with an error naming the wrong setting. (#3117 by @datlechin)
- A whole AI conversation lost when one part of it could not be read. (#3117 by @datlechin)
- SQL Server `MERGE` statements and procedure bodies failing when imported from a .sql file. (#3120 by @datlechin)
- Previous run's column headings left over an empty grid under the error of a script that failed partway. (#3119 by @datlechin)
- Row numbers of a longer previous result left beside the rows of a shorter one. (#3119 by @datlechin)
- Run executing an old sorted query after a column header was clicked while a query ran. (#3118 by @datlechin)
- SQL Server scripts refused, or cut to their first result set, over MCP, AppleScript and the AI assistant. (#3123 by @datlechin)
- SQL import into SQL Server sending `GO` lines to the server and splitting batches at each semicolon. (#3122 by @datlechin)
- SQL Server dumps failing on their first view, routine or trigger when restored with sqlcmd or SSMS. (#3125 by @datlechin)
- A leading `GO` line sent to SQL Server by MCP and AI assistant tools, and a `GO n` count ignored. (#3124 by @datlechin)
- App hanging for a minute when an import stopped on a failing statement several megabytes long. (#3125 by @datlechin)
- SQL Server Windows Authentication to another realm failing when the service principal name is over 128 bytes. (#3127 by @datlechin)
- Data grid's inline cell editor and cell viewer unreachable by VoiceOver. (#3126 by @datlechin)
- No Executing indicator or Stop button in the results status bar while a query tab runs its first query. (#3136 by @datlechin)
- ER diagram opening at 100% instead of fitted, then losing its zoom the first time you came back to its tab. (#3136 by @datlechin)
- Diagram Fit to Window stopping a scroll bar's width short when scroll bars are always shown. (#3136 by @datlechin)
- No Executing indicator or Stop button for a query tab with no result grid, in Output mode or on a query plan. (#3138 by @datlechin)
- MongoDB collections could not be created from **New Table…**. (#3131, #3145 by @datlechin)
- A new or empty MongoDB collection showing only `_id` instead of the fields its validator declares. (#3145 by @datlechin)
- MongoDB edits storing dates and ObjectIds as text, rounding integers past 2^53, or missing a numeric string `_id`. (#3145 by @datlechin)
- MongoDB inserts from the query editor and the data grid failing on a field named `""`. (#3132, #3157 by @datlechin)
- MongoDB filters, validators and pipelines with a `$type` or `$regex` object refused as "not a document MongoDB can read". (#3156 by @datlechin)
- **New Table…** offered on databases that cannot create a table, such as Redis and Kafka. (#3145 by @datlechin)
- Executing indicator and Stop button carried over for a moment onto the query tab switched to. (#3144 by @datlechin)
- MongoDB fields that could not be renamed or removed from the Structure tab. (#3132, #3161 by @datlechin)
- Structure tab edits made during a save, cleared without being saved. (#3161 by @datlechin)
- Rows not reloaded after a Structure save that failed partway through its statements. (#3161 by @datlechin)
- The front tab of every window reloading, and asking to discard edits, after an import, new table or structure change. (#3148 by @datlechin)
- Tabs showing old rows, columns, DDL or triggers after a save, import, structure change or materialized view refresh. (#3148 by @datlechin)
- Tables with hidden columns querying a dropped column, or omitting a new one, after a SQL import or structure change. (#3148 by @datlechin)
- First SQLite or libSQL query after a structure save showing the table's old columns, without the new column's values. (#3148 by @datlechin)
- Edits after a structure change using the table's old primary key, defaults and generated columns. (#3148 by @datlechin)

### Security

- SQL favorites deleted by another Mac's sync tombstoned again from this one, pushing the deletion back at it. (#3033 by @datlechin)
- Query history kept for a connection deleted on another Mac, including the statements' own text and its literals. (#3032 by @datlechin)
- A locked iPhone and iPad launch connecting to the last session, and asking to trust a host key, before Face ID. (#3014 by @datlechin)
- Code inside a plugin bundle, and its resource envelope, were not verified before the bundle was loaded. (#2956 by @datlechin)
- The system log holding query text, schema and table names, file paths and driver errors, which can include row values. (#2960 by @datlechin)
- Driver error messages and server replies published in the system log by database plugins. (#3081 by @datlechin)
- A chat tool registered at runtime could take the name of a tool TablePro ships. (#2384 by @J2TeamNNL)
- An open connection, a sheet and the app switcher preview left usable or visible behind the iOS app lock. (#2980 by @datlechin)
- **Require Face ID** turned off on iPhone and iPad without authenticating. (#2980 by @datlechin)
- SSH private keys pasted or picked on iPhone and iPad saved in plain text in the connections file. (#2986 by @datlechin)
- Test Connection on iPhone and iPad saving its credentials to the Keychain, synced with Sync Passwords on. (#2986 by @datlechin)
- Oracle and Dameng metadata reads, and Oracle's server-side export, captured by an object shadowing a `SYS` name. (#2999 by @datlechin)
- Code in a MongoDB collection, view or index name running when its DDL is run from a query tab. (#3150 by @datlechin)
- Statements hidden behind a backslash in a string skipped Safe Mode on PostgreSQL, DuckDB, SQL Server, SQLite and Dameng. (#3005 by @datlechin)
- Statements hidden inside a nested block comment skipped Safe Mode on PostgreSQL, DuckDB and SQL Server. (#3005 by @datlechin)
- Statements hidden behind a bracketed identifier skipped Safe Mode on SQL Server and SQLite. (#3005 by @datlechin)
- Statements hidden in dollar quotes skipped Safe Mode on DuckDB, Snowflake, Cassandra, and PostgreSQL with a non-ASCII tag. (#3005 by @datlechin)
- Statements hidden behind an engine's own literal or comment forms, such as `E'\''`, `'''` or `--1`, skipped Safe Mode. (#3005 by @datlechin)
- Statements hidden the same ways passed the one-statement check on MCP and AI chat queries. (#3005 by @datlechin)
- Writes hidden in a dollar-quoted string, a nested comment or a bracketed identifier skipped Safe Mode on iPhone and iPad. (#3005 by @datlechin)
- A quoted Redis command such as `"FLUSHALL"` skipping Safe Mode and the MCP destructive-statement check. (#3039 by @datlechin)
- `fts3_tokenizer` reachable from SQL on a libSQL Local File connection, where it could crash the app. (#3064 by @datlechin)
- SQL Server statements written after another without a semicolon skipped Safe Mode, on Mac, iPhone and iPad. (#3110 by @datlechin)
- SQL Server connections set to Required (skip verify) not encrypted past the login. (#3109 by @datlechin)
- Inline suggestions sending the query and table columns to the AI provider on Ask Each Time and Never connections. (#3116 by @datlechin)
- Stored MongoDB values and collection names that ran as shell code when a row was edited, duplicated or restored. (#3145 by @datlechin)
- Server-provided collection, database and index names that could break out of comments and strings in an MQL export. (#3132, #3153 by @datlechin)

## [0.75.0] - 2026-09-18

Runs on macOS 13 Ventura and later.
Credential profiles: one saved login shared by any number of connections.
Import RDS instances and Aurora clusters from AWS as connections.
Updates download in the background and install when you quit.
A rebuilt welcome window with Favorites, Recent, nested groups and drag and drop.
Find and Replace in the SQL editor, a Run button with more ways to run, and partitions in the sidebar.

### Added

- Delete for a Kafka topic, and `DROP TOPIC` in the Kafka query editor. (#2899 by @datlechin)
- Delete for a DynamoDB table. (#2899 by @datlechin)
- Credential profiles, one username and password shared by any number of connections. (#2853, #2876 by @datlechin)
- **Profiles** pane in Settings, listing credential profiles and SSH servers with how many connections use each. (#2876 by @datlechin)
- **Credentials** picker on a connection's Authentication section, with **Save These as a Profile…**. (#2876 by @datlechin)
- **Credential Profiles** toggle in Settings > Sync, and credential profiles in exported connection bundles. (#2879 by @datlechin)
- **Download and install updates automatically** in Settings > General. (#2865 by @datlechin)
- **Last checked** beside **Check for Updates…** in Settings > General. (#2865 by @datlechin)
- A line on the welcome window naming the version TablePro updated from, with a link to what changed. (#2816 by @datlechin)
- What's New window, from Help > What's New and from Settings > General. (#2865 by @datlechin)
- Update install mode and check frequency in the anonymous usage heartbeat. (#2816 by @datlechin)
- SQL Server alias, table and CLR types in the sidebar's **Types** section, each with a rebuilt `CREATE TYPE` statement. (#2856 by @datlechin)
- OceanBase MySQL-mode connection type on the MySQL driver. (#1748, #2741 by @J2TeamNNL)
- Server mode for a SQLite Remote Database File, editing a database on an SSH server in place. (#2831, #2835 by @datlechin)
- **System Databases and Schemas** for the sidebar tree, in View Options and Settings > General. (#2832, #2834 by @datlechin)
- Partitions nested under their parent table in the sidebar, with the bound and a count on the parent. (#2523, #2937 by @datlechin)
- **Partitions** for the sidebar tree, in View Options and Settings > General. (#2523, #2937 by @datlechin)
- Partitions for MySQL, MariaDB and Oracle tables, which were listed nowhere before. (#2523, #2937 by @datlechin)
- Favorites, Recent, sorting, drag and drop into groups, inline rename and tag search in the welcome window. (#2849 by @datlechin)
- **File > New Group…**, **File > Rename** and **View > Sort Connections By** for the welcome window. (#2849 by @datlechin)
- Favorites, Recent, nested groups, sorting and tag search tokens in the iOS connection list. (#2849 by @datlechin)
- **File > Import > Import from AWS…** for RDS instances and Aurora clusters, imported as connections. (#2852, #2857 by @datlechin)
- Per-table row filter, with an optional separate target filter, and row limit in data Compare & Sync. (#2537, #2854 by @datlechin)
- Row grid for data Compare & Sync with every column shown and each differing value marked. (#2537, #2854 by @datlechin)
- Acknowledgements entries for the four tree-sitter grammars the SQL editor ships. (#2878 by @datlechin)
- **Edit > Find > Find and Replace…** (`Cmd+Option+F`) and **Use Selection for Find** (`Cmd+E`) in the SQL editor. (#2893 by @datlechin)
- **Run** split button in the query editor with Run All Statements, Run Without Limit, Clear Query and Clear Results. (#2892 by @datlechin)
- **Stop** in the query editor while a query is running. (#2892 by @datlechin)
- **Query > Clear Query** and **Query > Clear Results**. (#2892 by @datlechin)
- Result chooser in the status bar, naming the result on screen and offering Pin, Unpin, Close and Close Others. (#2892 by @datlechin)
- A reason on a dimmed Run, Explain, Format or Favorite saying why it cannot run. (#2892 by @datlechin)
- Formatted JSON inspection and per-element editing for PostgreSQL `jsonb[]` and `json[]` columns. (#2897, #2903 by @datlechin)
- **New Schema…** and **Edit Schema…** for PostgreSQL, with owner, comment, privileges and a statement preview. (#2908, #2917 by @datlechin)
- Array element editor in the row inspector. (#2903 by @datlechin)
- **Keyword case** in Settings > Editor: completed keywords and functions follow the case you type. (#2833, #2902 by @datlechin)
- **View > Focus** submenu: Object List `Ctrl+Option+Cmd+L`, Editor `+E`, Results `+R`, Inspector `+I`, Assistant `+A`. (#2904, #2916 by @datlechin)
- **Network Encryption** on the Oracle connection form, matching `SQLNET.ENCRYPTION_CLIENT`. (#2919, #2935 by @datlechin)
- **No Database Selected** in the sidebar for a MySQL, MariaDB, TiDB or OceanBase connection with no database open. (#2950 by @datlechin)
- Favorite databases synced through iCloud.
### Changed

- Pairing approval in a window of its own when no window can host it as a sheet. (#2933 by @datlechin)
- System disclosure chevron on the row inspector's value and default menus. (#2928 by @datlechin)
- Minimum macOS lowered to 13.0 (Ventura). (#2874 by @datlechin)
- Toggle Filters on `Cmd+Shift+F`, leaving `Cmd+Option+F` to Find and Replace. (#2893 by @datlechin)
- The editor's find panel keeps the mode it was left in instead of reverting to Find each time it opens. (#2893 by @datlechin)
- Duplicate Connection shares a linked credential profile instead of copying its password. (#2876 by @datlechin)
- **Zoom In** and **Zoom Out** (`Cmd+=`, `Cmd+-`) in place of Increase and Decrease Text Size, zooming diagrams too. (#2847 by @datlechin)
- Updates download in the background and install when you quit, instead of asking each time. (#2813 by @datlechin)
- New versions roll out over 36 hours instead of reaching everyone at once. (#2815 by @datlechin)
- A scheduled update renames **Check for Updates…** to **Update Available…** instead of interrupting. (#2865 by @datlechin)
- The update window shows the release highlights, with the full changelog one click away. (#2815 by @datlechin)
- Data grid top row held across a refresh, matched by primary key. (#2825 by @datlechin)
- Data grid scroll reset to the first row on sort, filter and page change. (#2825 by @datlechin)
- Schema picker lists system schemas last, in place of its Show System Schemas toggle. (#2832, #2834 by @datlechin)
- Welcome window at a fixed size, remembering where it sits on screen. (#2868 by @datlechin)
- Welcome window list moved with the arrow keys instead of `Ctrl+J`, `Ctrl+K`, `Ctrl+H` and `Ctrl+L`. (#2849 by @datlechin)
- Connection switcher lists Favorites, Recent and groups at every depth. (#2849 by @datlechin)
- Connection rows without colored dots, on the Mac and on iOS. (#2849 by @datlechin)
- SQL Server sessions open with the ANSI SET profile the server requires, matching every other client. (#2855 by @datlechin)
- Compared columns in data Compare & Sync chosen per table, and saved with each table's key, filter and row limit. (#2537, #2854 by @datlechin)
- Query editor command bar with one control size, the container picker leading and the commands trailing. (#2892 by @datlechin)
- Approval cards name the statement and the connection, with **Reject** in place of **Cancel**. (#2936 by @datlechin)
- Scripts with their own `BEGIN` or `START TRANSACTION` run without a second transaction wrapped around them. (#2949 by @datlechin)
### Removed

- CodeEditSymbols, a dependency the editor linked and never called, from the app and from Acknowledgements. (#2873 by @datlechin)
- `Ctrl+Cmd+J` from the editor's reserved shortcuts. (#2877 by @datlechin)
- Result tab strip above the query results, and the "Query" heading above the editor. (#2892 by @datlechin)
- Trash button that cleared the query and the results under one name. (#2892 by @datlechin)
- **Auto-uppercase keywords** in Settings > Editor, replaced by **Keyword case**. (#2902 by @datlechin)
- `Escape` shortcut for Clear Selection in Settings > Keyboard. (#2918 by @datlechin)

### Fixed

- Filters cleared on a table coming back the next time that table is read.

- Oracle login hanging until the server gave up when it declined the network encryption negotiation. (#2919, #2935 by @datlechin)
- Oracle login timeout that never fired, leaving the connecting spinner up past its deadline. (#2919, #2935 by @datlechin)
- Crash from an Oracle server sending a marker packet, or an accept packet under 32 bytes, during login. (#2919, #2935 by @datlechin)
- Crash on launch when a pairing deep link opens the approval sheet. (#2930, #2933 by @datlechin)
- `Cmd+Return` inserting the highlighted completion instead of running the query while the autocomplete list is open. (#2940 by @datlechin)
- Wrong table dropped, truncated or opened from a PostgreSQL partition that lives in another schema. (#2523, #2937 by @datlechin)
- A PostgreSQL partition missing from the object list when its parent table is not readable. (#2523, #2937 by @datlechin)
- A PostgreSQL foreign-table partition listed twice, under Foreign Tables and under its parent. (#2523, #2937 by @datlechin)
- PostgreSQL Copy To failing on enum, composite and PostGIS columns, and dropping type lengths and precision. (#2934, #2943 by @datlechin)
- `Return` in the raw SQL filter accepting a suggestion nobody selected instead of applying the filter. (#2927 by @filipac)
- `Return` on a filter value replacing what was typed with the first suggestion. (#2927 by @filipac)
- Filter autocomplete opening a full column list where the editor's stays shut. (#2927 by @filipac)
- No autocomplete after an opening backtick or double quote, in the editor and the grid filter field. (#2923 by @datlechin)
- No type list after a PostgreSQL `::` cast until a character was typed. (#2925 by @datlechin)
- Twelve pull-down menus VoiceOver read without a name, the result chooser and the sidebar's schema picker among them. (#2929 by @datlechin)
- Autocomplete popup never opening again after a completion request came back with nothing. (#2915, #2921 by @datlechin)
- Completion popup opening by itself over an editor whose popup had already been dismissed. (#2921 by @datlechin)
- Escape and `Ctrl+Space` doing nothing after a completion request came back with nothing. (#2921 by @datlechin)
- Nested Elasticsearch fields showing as null in the grid, and filters on those leaves matching nothing. (#2905 by @digows)
- Typesense object array columns misaligning when an element omitted the field. (#2922 by @datlechin)
- Two disclosure chevrons on the connection form's Tags row. (#2928 by @datlechin)
- **Add tags** not opening the tag menu when the words themselves are clicked. (#2928 by @datlechin)
- `Esc` not leaving Vim's Insert mode in the SQL editor. (#2914, #2918 by @datlechin)
- Vim mode inert until the editor is refocused when it is turned on while the editor already has focus. (#2918 by @datlechin)
- A find bar open in one window swallowing `Esc` in every other window. (#2918 by @datlechin)
- `Tab` accepting an AI suggestion instead of the selected item in the autocomplete list. (#2918 by @datlechin)
- Drop Schema and Drop Database skipping Safe Mode's confirmation and Touch ID, and writing no audit record. (#2917 by @datlechin)
- New Database offered on a read-only connection, and running without Safe Mode's confirmation. (#2917 by @datlechin)
- Drop Schema failing on Redshift, CockroachDB and PGlite, which offered it with nothing behind it. (#2917 by @datlechin)
- Missing `CREATE SCHEMA` steps when duplicating a Redshift or CockroachDB database with more than one schema. (#2917 by @datlechin)
- Drop Schema promising to delete dependent objects on engines with no `CASCADE`, such as SQL Server and BigQuery. (#2917 by @datlechin)
- Recent Tables entries left pointing at tables in a dropped schema. (#2917 by @datlechin)
- `Tab` stopping at the sidebar, leaving the editor, data grid, inspector and assistant unreachable from the keyboard. (#2904, #2916 by @datlechin)
- Clear Selection enabled on a window with nothing to clear. (#2916 by @datlechin)
- PostgreSQL `box[]` cell split into fragments by the element editor, which read it with a comma. (#2913 by @datlechin)
- Empty PostgreSQL `jsonb` object copied to another engine as an empty array. (Copy Objects) (#2911 by @datlechin)
- Boolean dropdown on a PostgreSQL `bit(8)[]` column, and no element editor on `numeric(10,2)[]`. (#2910 by @datlechin)
- Two chevrons on the row inspector's `SET` field. (#2909 by @datlechin)
- Unicode whitespace dropped from a PostgreSQL array element when a sibling element was edited. (#2903 by @datlechin)
- Stale error banner over a pinned result after clearing the results of a failed query. (#2892 by @datlechin)
- `DROP TABLE` and `TRUNCATE TABLE` generated for Elasticsearch, Kafka, Weaviate and etcd, which have no SQL. (#2884, #2896 by @datlechin)
- Empty Elasticsearch and Weaviate exports, which asked the engine for `SELECT * FROM`. (#2899 by @datlechin)
- Drop Table and Truncate Table offered on every iOS engine, including Redis keys. (#2899 by @datlechin)
- Delete and Truncate offered on engines that have no statement for them. (#2896 by @datlechin)
- Truncate on a Redis database emptying whichever database the connection was on. (#2896 by @datlechin)
- Base64 text instead of the request in the Typesense drop and truncate confirmation. (#2896 by @datlechin)
- Imported connections pointing at an SSH profile that is not on the importing Mac. (#2879 by @datlechin)
- Syntax highlighting falling a second or two behind while typing quickly in the SQL editor. (#2880 by @datlechin)
- Beep and a question-mark badge when pressing `Ctrl+Cmd+J` in the SQL editor. (#2877 by @datlechin)
- Connections still reaching an SSH profile's old host and username after the profile was edited. (#2872 by @datlechin)
- SSH profile edits made on another Mac never reaching the connections that use it. (#2872 by @datlechin)
- Deleting an SSH profile leaving the connections that used it without a tunnel. (#2872 by @datlechin)
- SSH profile secrets left in the keychain when the profile was deleted on another Mac. (#2872 by @datlechin)
- An SSH profile editor reporting a save or a delete that never reached disk. (#2872 by @datlechin)
- Clearing a connection's password, or an inline SSH password or key passphrase, leaving the old one stored. (#2872 by @datlechin)
- Backups and restores running with no password when it comes from a password source or `~/.pgpass`. (#2872 by @datlechin)
- Password source failures during a backup or restore reported as a database authentication failure. (#2872 by @datlechin)
- SqlPackage password-exposure warning skipped on a restore, and on a connection using a password source or `~/.pgpass`. (#2872 by @datlechin)
- Saved passwords deleted from iCloud Keychain when TablePro for iPhone launched before its connections loaded. (#2872 by @datlechin)
- Stutter when scrolling a very long line in the SQL editor. (#2861 by @datlechin)
- Row inspector edits missing from the grid cell and gone from the inspector on reselect. (#2851, #2858 by @datlechin)
- Detached JSON cell editor writing into another record after a column filter or a sort moved the rows. (#2869 by @datlechin)
- NULL written into every selected row when a field they disagree on was cleared in the row inspector. (#2867 by @datlechin)
- Row inspector showing the discarded values after Discard Changes. (#2867 by @datlechin)
- One undo step per character when typing in a row inspector field. (#2871 by @datlechin)
- Text typed into a detached row inspector value window silently dropped once another row was selected. (#2870 by @datlechin)
- Row inspector's JSON view showing the row as it was while a detached value window was still writing it. (#2870 by @datlechin)
- Empty Procedures and Functions lists on every SQL Server connection. (#2855 by @datlechin)
- SQL Server rows that could not be saved on a table with a filtered index or an index on a computed column. (#2855 by @datlechin)
- SQL Server CLR and extended procedures and functions missing from the Procedures and Functions lists. (#2855 by @datlechin)
- SQL Server routines labelled encrypted when the account simply cannot read their source. (#2855 by @datlechin)
- SQL Server version detection on a patched server, which left `CREATE OR ALTER` unused since 2016. (#2855 by @datlechin)
- SQL editor jumping back while scrolling sideways near the start of a long line. (#2841, #2848 by @datlechin)
- Data sync scripts missing every UPDATE and DELETE. (#2537, #2854 by @datlechin)
- Data sync statements written to the source schema instead of the target. (#2854 by @datlechin)
- Numeric-looking text such as `007` written unquoted by data sync, and key matches that hit extra rows. (#2854 by @datlechin)
- Data sync pairing arbitrary rows on a key that is not unique. (#2854 by @datlechin)
- Data sync inserts failing on SQL Server identity and PostgreSQL `GENERATED ALWAYS` columns. (#2854 by @datlechin)
- Text columns compared as timestamps, and keys that differ only in case never synced. (#2854 by @datlechin)
- Data sync scripts including tables never compared, or rows that changed after comparing. (#2854 by @datlechin)
- Structure sync scripts written from a schema that changed after it was compared. (#2859 by @datlechin)
- Apply unavailable for a second sync in the same Compare & Sync window. (#2854 by @datlechin)
- Choosing a source, target, mode or option during Apply cancelling the running sync. (#2854 by @datlechin)
- Apply offered for a target switched to Read-Only after it was picked. (#2854 by @datlechin)
- Compare & Sync reporting nothing written after a sync had written to the target. (#2854 by @datlechin)
- Rolled-back data sync on MyISAM tables reported as leaving the target unchanged. (#2854 by @datlechin)
- Cancelling a repeated data comparison clearing the previous results. (#2854 by @datlechin)
- Table whose data comparison failed stuck included with no way to exclude it. (#2854 by @datlechin)
- SSH settings dropped from a Mac connection after syncing from the iPhone app, turning off its tunnel or remote file. (#2846 by @datlechin)
- Remote database file path and access mode dropped when a connection was exported, shared as a link, or imported. (#2845 by @datlechin)
- Remote database file connections hanging for minutes when SSH dropped silently, with Cancel doing nothing. (#2843 by @datlechin)
- Stutter when scrolling a long line while Find highlights many matches. (#2862 by @datlechin)
- Remote database file reaching the previous server after the connection's host, port, or user was changed. (#2843 by @datlechin)
- Favoriting, moving or reordering a connection reverting a Safe Mode level changed in its window. (#2849 by @datlechin)
- Connections in groups nested more than three levels deep missing from the welcome window. (#2849 by @datlechin)
- Linked folder and Team Library connections to two databases on one host treated as one connection. (#2849 by @datlechin)
- Slow typing and scrolling in a very long line with word wrap on. (#2863 by @datlechin)
- New, duplicated and moved connections placed at the top of their group. (#2849 by @datlechin)
- Password sources skipped after an older connection store was renumbered. (#2849 by @datlechin)
- Connections from a cancelled New Group sheet moved into the next group created. (#2849 by @datlechin)
- Search in the welcome window hiding matches inside collapsed groups. (#2849 by @datlechin)
- Memory spike when dragging selected text in an editor that holds a very long line. (#2864 by @datlechin)
- Blank line added to text dragged from an editor for every extra cursor in the document. (#2864 by @datlechin)
- Connection switcher showing a dropped connection as connected and checking the wrong one in a second window. (#2849 by @datlechin)
- Welcome window changes that failed to save shown as saved. (#2849 by @datlechin)
- Linked folder connection losing its SSH, SSL and Safe Mode settings on connect. (#2849 by @datlechin)
- iOS connection edit resetting the order, color, query timeout and extra tags. (#2849 by @datlechin)
- iOS group delete leaving its subgroups behind, and tag counts reading only the first tag. (#2849 by @datlechin)
- iOS sync overwriting a connection edited while the sync ran. (#2849 by @datlechin)
- iOS Duplicate losing the password, SSH secrets, client certificates and file access. (#2849 by @datlechin)
- Update preferences overwritten by the app at every launch instead of following the setting. (#2813 by @datlechin)
- No automatic update checks on a fresh install, and a permission prompt on the second launch. (#2865 by @datlechin)
- No automatic update checks at all with the usage heartbeat off and **Reopen Last Session** chosen. (#2865 by @datlechin)
- Architecture error shown when a plugin actually needs a newer version of TablePro. (#2814 by @datlechin)
- Sidebar, completion and other windows missing a change to a table, view, routine, trigger, type, schema or database. (#2819, #2821 by @datlechin)
- Saving a staged Drop or Truncate running the selected query tab's statement again. (#2821 by @datlechin)
- Dropped tables left staged after a partly failed save, and drops staged in another database unstaged on refresh. (#2821 by @datlechin)
- Table tab showing another database's rows after a database switch on PostgreSQL, Redshift and CockroachDB. (#2820 by @datlechin)
- Wrong approximate row count for a PostgreSQL or PGlite table outside the current schema. (#2822 by @datlechin)
- Queued queries running on a reopened connection, or stalling it, after a disconnect. (#2824 by @datlechin)
- Redis keys read from the wrong database when switching databases while a load was running. (#2824 by @datlechin)
- "This tab is on" error on a table tab for the previous database when it reloads during a database switch. (#2824 by @datlechin)
- Table on another database opening empty with no error while the connection switches database. (#2824 by @datlechin)
- Reopen Closed Tab removing the closed tab without reopening it when its connection's window already had tabs. (#2829 by @datlechin)
- Unchecked and soloed filter rows dropped from a table's saved filters after switching tabs. (#2827 by @datlechin)
- Table opened in another database from a link, MCP or AppleScript bound to the current schema. (#2828 by @datlechin)
- Recent table opened before connecting reopening a same-named table in another schema, and listed twice. (#2828 by @datlechin)
- AI and Copilot schema context listing a table with the columns of a same-named table in another schema. (#2830 by @datlechin)
- Inline cell editor left open over a different row after a refresh. (#2825 by @datlechin)
- Row selected by Back or Forward dropped once the table finished loading. (#2825 by @datlechin)
- Data grid jumping to the top on a later reload after a page change failed. (#2825 by @datlechin)
- System databases such as `mysql` missing from the database switcher, the tab database picker and Open Quickly. (#2832, #2834 by @datlechin)
- SQL Server and ClickHouse system databases listed as user databases once the database switcher finished loading. (#2834 by @datlechin)
- Cmd+scroll not zooming the ER diagram or the query plan diagram. (#2840 by @datlechin)
- Oracle system schemas such as `SYS` and `XDB` listed with user schemas. (#2839 by @datlechin)
- Dameng `SYSDBA` schema hidden from the sidebar and listed under System. (#2839 by @datlechin)
- TiDB's `INFORMATION_SCHEMA` and `PERFORMANCE_SCHEMA` listed as user databases on a MySQL or MariaDB connection. (#2838 by @datlechin)
- SQL Server database size and table count showing the current database's numbers, and no size at 2 GB or more. (#2837 by @datlechin)
- ClickHouse databases with no tables missing from the database switcher and database statistics. (#2836 by @datlechin)
- Stale write-ahead log replayed over a freshly fetched copy of a remote SQLite database. (#2842 by @datlechin)
- Remote database copy reused after a commit that did not grow its write-ahead log. (#2842 by @datlechin)
- Killed remote `VACUUM INTO` snapshot reported as a successful copy. (#2842 by @datlechin)
- Interrupted remote snapshot files left on the server. (#2842 by @datlechin)
- Local working copies of remote databases kept forever. (#2842 by @datlechin)
- Clicks, drags and the hand pointer landing on the wrong table or plan step once a diagram is zoomed. (#2844 by @datlechin)
- ER diagram table held at the edge of the view sliding away from the pointer, or auto-pan not starting when zoomed out. (#2850 by @datlechin)
- ER diagram scrolling on its own after a table drag was interrupted by a tab or connection switch. (#2850 by @datlechin)
- Fit to Window on an ER diagram fitting empty space left behind by a dragged table. (#2850 by @datlechin)
- Query plan mode, selected step, zoom and scroll lost on a mode or tab switch, or zoom carried over to another plan. (#2850 by @datlechin)
- Zoom Out on a diagram at 5% jumping to 1%. (#2850 by @datlechin)
- An AWS profile backed by IAM Identity Center, or an assume-role chain rooted on one, failing to authenticate. (#2857 by @datlechin)
- AWS SSO sign-in leaving the `aws` CLI unable to refresh its own token. (#2857 by @datlechin)
- AWS SSO, STS and RDS unreachable in the China, GovCloud and secret partitions. (#2857 by @datlechin)
- Auto-uppercase keywords leaving `ADD`, `MERGE`, `CALL`, `COMMENT` and 17 more in the case they were typed. (#2912 by @datlechin)
- Autocomplete committing a different column between launches when two scored the same. (#2907 by @datlechin)
- MongoDB autocomplete inserting `$MATCH` and `DB`, which the server rejects. (#2902 by @datlechin)
- ClickHouse autocomplete offering 18 function names the server rejects, `TOSTRING` and `UNIQ` among them. (#2902 by @datlechin)
- Completion inserted beside a non-ASCII prefix instead of replacing it: `SELECT 名` became `SELECT 名名前`. (#2902 by @datlechin)
- Caret landing after the closing parenthesis when accepting a function in the filter panel's Raw SQL field. (#2902 by @datlechin)
- Run and Reject did nothing on every approval card but the first when a turn proposed several tool calls. (#2936 by @datlechin)
- Return answered an arbitrary approval card when more than one was waiting. (#2936 by @datlechin)
- A reply still arriving was lost when its window closed, its connection dropped, or its session ended. (#2936 by @datlechin)
- The assistant keeping a provider and its open stream for the session after a window closed over an approval card. (#2936 by @datlechin)
- Data race on the server version of a PostgreSQL, Redshift or CockroachDB connection while it closes. (#2947 by @datlechin)
- Structure sync scripts refused for tables that had not changed since they were compared. (#2946 by @datlechin)
- MySQL and MariaDB indexes listed in a different order each time a table's structure loads. (#2946 by @datlechin)
- `START TRANSACTION READ WRITE` syntax error on MySQL and MariaDB 5.5 when saving, importing or running several statements. (#2949 by @datlechin)
- A batch whose transaction failed to start reported as a failed commit of its first statement. (#2949 by @datlechin)
- No tables listed for a MySQL server that answers `information_schema` with nothing or an error. (#2950 by @datlechin)
- Tables and routines of the previous database, or none, shown with no error when a newly opened database fails to load. (#2950 by @datlechin)
- PostgreSQL columns copied to another engine losing length, precision, scale and fractional seconds. (#2951 by @datlechin)
- Copying an Oracle `NUMBER` with a negative or oversized scale to another engine failing. (#2951 by @datlechin)
- Copying `CHAR` text with accented characters into ClickHouse failing. (#2951 by @datlechin)
- Copying a table to MySQL, SQL Server or Oracle failing when a key, foreign key or index is too wide for it. (#2951 by @datlechin)
- Column collation dropped by PostgreSQL Copy To, table DDL, column type changes and column reorder scripts. (#2952 by @datlechin)
- PostgreSQL Copy To failing on a column default that passes a sequence to a function or casts it to a type. (#2952 by @datlechin)
- Compare & Sync rewriting a column's collation while collation differences are ignored. (#2952 by @datlechin)
- PostgreSQL expression indexes missing from the Indexes tab and Copy To, or shown without their expression keys. (#2953 by @datlechin)
- PostgreSQL `INCLUDE` columns shown, copied and recreated as index key columns. (#2953 by @datlechin)
- PostgreSQL Copy To failing on a `gin_trgm_ops` index, or a partial index naming a type or function in another schema. (#2953 by @datlechin)
- PostgreSQL Copy To and index renames losing an index's operator classes, collation, sort order and storage parameters. (#2953 by @datlechin)
- PostgreSQL SP-GiST, HNSW, IVFFlat and BLOOM indexes shown as BTREE on the Indexes tab and rebuilt as B-tree by an index edit. (#2953 by @datlechin)
- Compare & Sync treating two PostgreSQL indexes that differ only in type as the same index. (#2953 by @datlechin)
- SQL Server clustered indexes recreated as nonclustered by Copy To or an index edit. (#2953 by @datlechin)
- ClickHouse data-skipping indexes dropped by an index edit on the Indexes tab. (#2953 by @datlechin)
- Copy To from Redshift, Snowflake or BigQuery creating indexes from table keys and failing on a second table in one schema. (#2953 by @datlechin)
### Security

- Oracle login continuing in clear text when the server picked an encryption algorithm but sent no key material. (#2919, #2935 by @datlechin)
- Pairing approval never showed the address the one-time code is delivered to. (#2930, #2933 by @datlechin)
- A pairing link whose connection allowlist failed to parse widened the request to every connection. (#2930, #2933 by @datlechin)
- Sparkle 2.10.0, carrying installer fixes for a symlink attack and a privilege escalation under root. (#2865 by @datlechin)
- SQLite denies the `fts3_tokenizer` function, which could crash the app from a crafted query on any connection. (#2835 by @datlechin)
- The AI assistant refuses statements that read or write files or run server code (ATTACH, LOAD, VACUUM INTO). (#2831, #2835 by @datlechin)
- Remote `VACUUM INTO` snapshot created world-readable beside a database with stricter permissions. (#2842 by @datlechin)
- AWS SSO access token cached world-readable in `~/.aws/sso/cache`. (#2857 by @datlechin)
- The AI assistant could write to a connection other than its own, with that connection's Safe Mode skipped. (#2936 by @datlechin)
- The AI assistant could read the schema and DDL of any saved connection by id, including one with AI access turned off. (#2936 by @datlechin)

## [0.74.0] - 2026-09-13

### Added

- Strikethrough on a row queued for deletion, and an underline on a new row or an edited value.
- Google Cloud Spanner as a registry plugin over the REST API. (#1226, #2480)
- Weaviate as a registry REST plugin, collections as tables. (#1724)
- TiDB and Databend connection types on the MySQL driver. (#1066, #2514)
- Empty state in the inspector and the assistant for a connection that is not up.
- **Check connections** in Settings > General, including Only when I use the connection. (#2700)
- Cloudflare R2 SQL driver, read-only, for Iceberg tables in R2 Data Catalog. (#2030)
- Tips for preview tabs, Open Quickly, and query history.
- Full changelog from Help and Software Update settings.
- **Enable Plugin**, **Open Plugin Settings** and **Edit Connection…** on a connection whose driver cannot load.
- Invisible characters shown in the SQL editor: control characters, zero-width spaces, bidi controls and special spaces. (#2717)
- **Remove Invisible Characters** in the Query menu. (#2717)
- **Show invisible characters** in Settings > Editor. (#2717)
- Warnings in the SQL editor for full-width punctuation, curly quotes and non-ASCII spaces. (#2717)
- Highlight rules that color data grid rows or cells by value. (#2723)
- **Encoding** option for MySQL and MariaDB, with **UTF-8 via Latin 1** for Latin 1-written databases. (#2725)
- **Refresh Materialized View…** on PostgreSQL, with a concurrent refresh where the view qualifies. (#2726)
- **Show DDL** and **Copy DDL** for views and materialized views. (#2726)
- **Edit Comment…** for PostgreSQL tables, views, materialized views and foreign tables. (#2726)
- UTF-16 LE, UTF-16 BE and Windows-1252 in the SQL import encoding menu.
- Map view for a result holding a geometry column, drawn with MapKit over Apple's own tiles. (#2532)
- **Max INSERT size** for SQL export, 1 MB by default. (#2533)
- Largest INSERT written, in the SQL export summary. (#2533)

### Changed

- Syntax-highlighted, scrollable statement in the query confirmation, with **Copy All** and the caller's name. (#2759)
- 5 MB smaller app bundle.
- 7 MB smaller DMG download.
- Connect progress reads as a labelled bar, with a step named only where the app is waiting on something outside itself.
- BigQuery Google sign-in runs from a **Sign In** prompt, and its refresh token is kept in the keychain.
- First launch opening on the welcome window, whose empty list offers the sample database and import from another app.
- New Connection… and Import on the welcome window, named as in the File menu.
- Open Project Folder… in File > Import.
- First-launch tour replaced by a one-page welcome sheet, shown again from Help > Getting Started.
- Beancount connections held at Safe Mode Read-Only. (#2030)
- MySQL sessions on the server's default `utf8mb4` collation.
- Structure editor options the connected server does not support left out, FULLTEXT and SPATIAL among them.
- Structure tab read-only on a view, a materialized view, a foreign table or a system table outside PostgreSQL. (#2726)

### Removed

- Focus Border color in the theme editor.

### Fixed

- Editor and results divider of one query tab following whichever tab in the pane was opened first.
- Divider position of every query tab ever opened kept in preferences forever, slowing every launch.
- Data grid and bottom bar cut off at both edges in a narrow window, with rows and pagination buttons out of reach.
- Filter panel wider than the pane when a table has a long column name.
- `bytea` values written as a bit string in a PostgreSQL SQL export, which no restore accepts. (#2533)
- A gzipped SQL export emptying the file it was overwriting before compressing, and deleting it on failure. (#2533)
- Parts of a split SQL export left on disk unnamed when a later part could not be written. (#2533)
- `SET IDENTITY_INSERT` missing from every part after the first of a split SQL Server dump. (#2533)
- `CREATE TYPE` and `CREATE SEQUENCE` left out of a SQL export with no warning when the lookup failed. (#2533)
- Stop doing nothing while a gzipped SQL export was compressing. (#2533)
- Export status never reaching the progress sheet, and an import showing a row count in place of its own. (#2533)
- Binary values unrestorable in an Oracle SQL export. (#2533)
- Transfer or copy of a table of megabyte values rejected as one oversized `INSERT`. (#2533)
- Multi-row INSERT statements Oracle cannot parse when importing a CSV, JSON or XLSX file. (#2533)
- Multi-row INSERT statements Oracle cannot parse in a SQL export. (#2533)
- Minutes spent rendering hex literals when a SQL export reached a binary column. (#2533)
- ClickHouse **Drop Partition** and **Detach Partition** hitting the sidebar's database, unconfirmed.
- Import listing one database's tables and mapping their columns while the rows went to another.
- **New Table** created in the database the sidebar moved to rather than the one its own tab names.
- **Show All Tables** listing whichever database a cross-database tab last left the connection on.
- Sidebar **Refresh** reloading the object list from a container the user is not browsing.
- Wrong export row total where the objects picked span more than one database.
- Snowflake foreign keys into another database opening the current database's same-named table.
- Wrong database read, and written, by a connection whose startup commands select one of their own.
- **None** in the foreign key picker's Label menu forgotten on reopen.
- Elasticsearch `geo_point` columns classified as integers.
- MySQL and MariaDB geometry values losing their SRID.
- MySQL `GEOMETRYCOLLECTION` columns classified as text.
- Empty `GEOMETRYCOLLECTION` from MySQL rendered as invalid WKT.
- MySQL geometry with a Z or M ordinate read from the wrong offset.
- Elasticsearch `geo_shape` values cut off at 10,000 characters.
- A tab stranded in JSON or Chart mode, with no way back to Data, after a statement that returns no columns.
- **Prompt for password** lost when importing a TablePlus connection set to **Ask everytime**.
- TablePlus import saving a password for a connection TablePlus was set never to store one for.
- TablePlus import reading the CA certificate and client key paths the wrong way round.
- MySQL and MariaDB reads of an object in another database answering about the current database's. (#2769)
- Nested foreign key chevrons in the row inspector pointing into the database the sidebar is on rather than the referenced one.
- Ref Columns in the structure editor stuck on **Custom…** after one failed read, with no error and no retry.
- Ref Columns reading the sidebar's database instead of the tab's.
- Empty **Ref Table** menu in the structure editor on MySQL, MariaDB, TiDB, PostgreSQL, CockroachDB, Redshift, SQL Server and DuckDB.
- **New Trigger** and **Drop Trigger** naming the sidebar's database rather than the table's.
- `describe_table` over MCP answering with one database's columns beside another's indexes, foreign keys, row count and DDL.
- Foreign key arrow replacing the tab you were reading. (#1421)
- Applied filter left in the panel after cancelling the unsaved-changes alert on a foreign key jump.
- Select All painting the whole column header row as selected, and leaving a cell cursor on the first cell.
- Column header shown as selected after a cell drag reached the first and last row of the page.
- No outline around a swept cell block whose rows reached both ends of the page.
- Cmd+clicking a selected column header never deselecting it.
- Escape not clearing the selection after Select All.
- Silently lost edit on a table with no primary key holding a `FLOAT`, `DOUBLE` or `JSON` column.
- A save on a table with no primary key reporting success when it matched no row.
- SQL Server and Oracle reporting zero rows affected for every `INSERT`, `UPDATE` and `DELETE`.
- Query confirmation dialog cut to the first 200 characters of the statement. (#2759)
- Statement folded onto one line and cut at 400 characters in an MCP client's approval prompt.
- Blank line under "Are you sure you want to execute this query?" when confirming a rename.
- Row numbers and their divider painted over the find bar, the filter panel and the result tab bar.
- Empty Columns tab and no autocomplete for PostgreSQL materialized views. (#2726)
- Discard restoring a different row than the one edited under a column value filter.
- Add Row under a column value filter selecting and opening the wrong row for editing.
- Data grid ignoring the theme's background, text, alternate row, NULL, boolean and row number colors.
- Text past the first 64 KB of a UTF-16 SQL import arriving byte-swapped.
- SQL import failing on a file whose encoding is not UTF-8 when a character lands on a 64 KB boundary.
- Garbled non-Latin text saved from iPhone and iPad to MySQL servers that force a Latin 1 session. (#2725)
- **Encoding** ignored on iPhone and iPad by a MySQL connection synced from the Mac. (#2725)
- Binary MySQL columns shown as text on iPhone and iPad, and searched with `LIKE`.
- Crash opening a MySQL result whose column has no name on iPhone and iPad.
- Wrong SQLSTATE code in PostgreSQL, Redshift, CockroachDB and PGlite error messages.
- Read-only write explanation never shown on PostgreSQL servers.
- Trigger editing and the New Trigger template failing on PostgreSQL 13 and earlier.
- Reindexing a whole PostgreSQL database failing before PostgreSQL 16.
- Schema copy, check constraint rename, column reorder and role editing failing on older PostgreSQL servers.
- FULLTEXT and SPATIAL index types creating a plain B-tree index on PostgreSQL.
- Table list, foreign keys, triggers, check constraints, types and grants failing on PostgreSQL 9.1 to 9.5. (#2734)
- Wrong index column order on PostgreSQL 9.4 and earlier.
- Sequences missing from SQL dumps of PostgreSQL 9.6 and earlier.
- Create Database failing on PostgreSQL 9.6 and earlier.
- PostgreSQL unique and primary key indexes shown as plain indexes.
- PostgreSQL triggers shown as disabled.
- PostgreSQL `NOT VALID` check constraints shown as validated.
- Redshift `DISTKEY` missing from a table's indexes.
- `CYCLE` dropped from PostgreSQL sequences in SQL dumps.
- PostgreSQL index columns and enum labels containing a comma or a space split apart.
- Foreign keys to a partitioned table listed once per partition on PostgreSQL 12 and later.
- PostGIS values left as hex after switching schema.
- Open transaction aborted when a PostGIS value could not be converted.
- PostgreSQL all-tables metadata failing for a mixed-case table name.
- Default PostgreSQL schema taken from the schema list rather than the search path.
- Safe Mode minimum from a configuration profile missing from the toolbar, the Database menu and the connection form. (#2030)
- PostgreSQL connection hanging after running `COPY FROM STDIN` or `COPY TO STDOUT` in the query editor and on iOS.
- Table, view and column comments missing from a PostgreSQL SQL export. (#2726)
- Stop not ending queries on MySQL and MariaDB servers without TLS.
- Wrong results after MySQL retakes a dropped connection, on a session that had set a variable, a session setting or a database.
- Session state set by the `/*! ... */` statements a MySQL dump writes counting as a comment.
- Users & Roles failing, Stop not ending queries and sequences listed as tables on TiDB servers opened as MySQL.
- Truncated, unformatted release notes in the update dialog, with fixes listed before new features.
- Blank welcome window list when a search matched nothing and a favorite existed.
- Welcome window reading No Connections while a tag filter hid every connection.
- Favorited connection inside a group listed twice on the welcome window.
- Missing red wash on a row deleted together with a new, unsaved row.
- Welcome window tag filter stuck on a tag no connection carries any more, hiding every connection.
- Collapsing every group on the welcome window undone at the next launch.
- Linked Folders and Team Library connections ignoring the welcome window search, with no context menu.
- Dragging a connection in filtered welcome window results snapping back without moving it.
- Welcome window context menu leaving linked connections out of a mixed selection.
- Idle metadata connections held open for the life of the app, up to six per connection. (#2700)
- MongoDB connections reading as healthy after the server went away. (#2700)
- Password prompt raised by a background reconnect, on whichever window was in front. (#2700)
- Health check entering the same connection as a running import. (#2700)
- Startup commands, query timeout, database and schema lost after a health check quietly reconnected. (#2700)
- Table transfer abortable by Stop from an unrelated tab, part-applied. (#2700)
- SQLite, DuckDB and Teradata connections pinged every 30 seconds despite opting out of health checks. (#2700)
- Data grid dropping the UTC offset from a `timestamp with time zone` value. (#2702)
- Edits accepted on a SQLite remote file, which only ever changed the local copy. (#2030)
- Oracle `TIMESTAMP` values carrying a `Z` the column never stored. (#2702)
- Timestamp shown an hour late, and its time lost on an edit, when the value falls in the reader's daylight-saving gap. (#2702)
- Timestamp stored on a day the reader's time zone skipped rendering as raw text with no date picker. (#2702)
- Sub-second precision missing from timestamp cells, merging distinct values into one entry in the column filter. (#2702)
- Grid cells still reading in the old time zone after the Mac's time zone changed. (#2702)
- Connection colour set on an iPhone not showing on the Mac, and the reverse.
- Connection still reading as read-only on an iPhone after read-only was turned off on the Mac.
- Window rebuilding its own layout three times while a connection opens.
- Connecting screen naming the wrong step for the first half second of a connect.
- Spinner flash in the object browser on Oracle, Snowflake, BigQuery, Trino and Dameng.
- Start of every line hidden in the SQL editor after a long line was removed. (#2709)
- Query error underlines on the wrong text or missing after a tab switch or loaded query, with no way to read them.
- Start of a line hidden under the line numbers after moving to it in a horizontally scrolled editor.
- Editor jumping sideways on each keystroke in a long line while scrolled horizontally.
- Cursor left off screen after pasting a long line.
- Option+Delete and Option+Arrow splitting an emoji or accented letter in the SQL and JSON editors.
- Line number column keeping a stale width after the line count drops below 1,000 or the font size changes.
- BigQuery statements broken by an apostrophe or a backslash in a value or filter.
- BigQuery grid inserts writing `__DEFAULT__` into columns, and saving byte values as NULL.
- BigQuery grid edits failing with type errors after a reconnect.
- BigQuery grid edits matching more rows than the edited one when a value started with `{` or `[`.
- BigQuery filters with starts with, ends with, not contains, between, regex or is empty ignored.
- BigQuery **No limit** query timeout stopping jobs after 30 seconds.
- BigQuery Google sign-in opening the browser again on every connect.
- Crash reading a malformed BigQuery service account key.
- `ARRAY<BOOL>` columns opening a checkbox editor, and `BYTES` columns editable as text.
- Line after the data grid's row numbers drawn twice as thick as the other column lines.
- `#` heading in the data grid darker and dimmer than the headings beside it.
- Row numbers showing the scrolled columns through them on every other row in dark mode.
- Row numbers keeping the selection's accent colour after the data grid lost focus.
- Clicks and double-clicks below the last row ignored in the row-number column.
- Column headings out of line with their columns after moving to a column hidden under the row numbers.
- Data grid row menu instead of the Structure menu when right-clicking a pinned row number on the Structure tab.
- VoiceOver finding no row over a pinned row number.
- Column lines showing through the row numbers below the last row.
- Empty rows below the last row striped brighter than the rows in dark mode.
- Row numbers keeping their old stripes after turning alternate rows off or changing the row height.
- TablePlus imports of SQL Server, CockroachDB, Cloudflare D1, libSQL and Elasticsearch typed so they never connect.
- DuckDB file connections imported from TablePlus without their file.
- Unsupported engines imported silently and checked by default, or dropped from a Beekeeper Studio import.
- Import preview calling an unrecognized database type "not installed".
- Imported connections unable to connect when the source app spelled the engine name in a different case.
- Wrong default port on Redshift and CockroachDB connections imported without one.
- Object browser replaced by "No Tables" for a database with procedures but no tables.
- Procedures, functions and triggers missing from the object browser on Oracle, Snowflake, BigQuery and Dameng.
- Empty schema list labelled "No Datasets" on Oracle, Snowflake, Dameng and Trino.
- Connect error blaming a missing plugin for a connection whose database type is not recognized.
- Connecting silently switching a disabled plugin back on.
- Plugin install error replaced by "not installed" when connecting.
- Test Connection doing nothing after installing the plugin it asked for.
- Safe Mode and run buttons misreading statements beside invisible characters, CRLF or MySQL conditional comments.
- Connecting removing a plugin that failed to load, and its settings, when no replacement could be downloaded.
- Disabled plugin's code loaded when a connection looked up its driver.
- Failed connect from an opened file or URL titled "Disconnected", with Reconnect as its only fix.
- Database error messages hiding invisible characters, such as a backspace quoted back from a query. (#2717)
- Connection Failed alert covering the window that already showed the same failure.
- Invisible control characters typed into a query by an input method or a Control-key chord such as Ctrl+Option+H. (#2717)
- Escape and Tab taken from an input method mid-composition in the SQL editor, and AI suggestions shown during it.
- Statement with a NUL character running only up to it on SQLite and PostgreSQL, dropping its WHERE clause. (#2717)
- Vim Replace mode writing an invisible character for Backspace and keypad Enter. (#2717)
- Option and Control chords editing text in Vim Normal and Visual mode, and Vim's Ctrl commands never running. (#2717)
- Line and paragraph separators (U+2028, U+2029) shown as line breaks the database does not see. (#2717)
- Stop on Cloudflare D1, libSQL and Trino cancelling a sidebar read instead of the running query.
- Numeric-looking filter values sent unquoted to text columns when a table first opens or after a foreign key jump.
- Missing column comments, identity flags and generated flags on PostgreSQL views, partitioned and foreign tables.
- Wrong primary key columns when another table reuses the key's constraint name on PostgreSQL and Redshift.
- Restore reported as failed after a complete restore into a PostgreSQL server older than `pg_restore`.
- Garbled non-Latin text saved to MySQL and MariaDB servers that force a Latin 1 session. (#2725)
- Garbled non-Latin text when restoring a MySQL or MariaDB SQL export through a Latin 1 client. (#2725)
- Curly quotes, € and other Windows-1252 symbols shown as invisible characters after `SET NAMES latin1`.
- `Illegal mix of collations` comparing a column with a user variable on MySQL 8.
- GEOMETRY values from a parameterized MySQL query shown as raw bytes.
- Earlier row's text repeated in later rows of a parameterized MySQL query once a value passed 64 KB.
- Wrong row deleted or updated after an edit took a row out of a column value filter.
- Garbled non-ASCII text on PostgreSQL databases not encoded in UTF-8 after `RESET ALL` or `DISCARD ALL`.
- Garbled or double-encoded non-ASCII text on iOS with PostgreSQL databases not encoded in UTF-8.
- Garbled non-ASCII text when restoring a PostgreSQL SQL export into a database not encoded in UTF-8.
- Display As formats and foreign key labels lost on a rename, and kept with column layouts after deleting a connection.
- Foreign key value picker failing to read a referenced table in another MySQL database. (#2768)
- MySQL table reached through a foreign key keeping its own filters, column layout, highlight rules and Display As formats. (#2768)
- Referenced database shown as a schema in a MySQL tab title and in the foreign key picker's header. (#2768)
- Composite foreign keys listing mismatched column pairs on iOS, CockroachDB and Redshift.
- Foreign keys missing on iOS for a PostgreSQL role that does not own the table.
- Redshift foreign keys from other schemas shown on a table.
- PostgreSQL view definitions without `security_barrier`, `security_invoker` or the check option. (#2726)
- PostgreSQL view definitions that bind to another schema's tables when run elsewhere. (#2726)
- `CREATE TABLE` in Structure > DDL for a PostgreSQL view or materialized view. (#2726)
- **Edit View Definition** in the Database menu opening a same-named view from the browsed schema. (#2726)
- **Edit View Definition** enabled in the Database menu on a read-only connection. (#2726)
- Enum types and sequences written in front of a PostgreSQL view's DDL. (#2726)
- Garbled ClickHouse text whenever another value in the same result held binary data.
- Carriage returns, quotes, NUL bytes and Enum type names shown with backslash escapes on ClickHouse.
- Edits and deletes matching no row on ClickHouse tables with a binary value in the row.
- Binary ClickHouse values written as replacement characters by an export, an object copy and a compare. (#2725)
- ClickHouse export with a **Row limit** failing with a syntax error. (#2725)
- Non-ASCII SQL Server filter values turned into `?` and matching the wrong rows on non-Unicode collations.
- Empty structure, missing indexes and failed renames for non-ASCII SQL Server object names on non-Unicode collations.
- Changing a defaulted SQL Server column failing when a name contains a quote or non-ASCII text.
- CockroachDB DDL, view definition and index reads ignoring the schema of an object outside the current schema. (#2726)
- Silent replay of a PostgreSQL statement on a new connection after a drop, a lost `COMMIT` reported as saved included.
- Query timeout and startup commands missing after the PostgreSQL driver reconnected on its own.
- Server Dashboard sessions, metrics and slow queries failing on PostgreSQL 9.6 and earlier.
- One unanswered metric emptying the whole Server Dashboard metrics panel on PostgreSQL, Redshift and CockroachDB.
- MCP `get_server_dashboard` reporting a panel the server could not read as an empty list.
- Backup and restore failing on PostgreSQL 9.1 when the `pg_dump` or `pg_restore` found first is version 15 or later.
- Missing execution time in query plans on PostgreSQL 9.3 and earlier.
- Cross-engine copy and JSON import creating `jsonb` columns on PostgreSQL 9.3 and earlier.
- SQL Server edits and deletes matching no row when the row is identified by a binary column.
- SQL Server parameters sent to the wrong placeholders when a column name holds a question mark.
- Maintenance offered on views and sequences, where the server skips or refuses it. (#2726)
- Maintenance running against a same-named object in another schema. (#2726)
- Maintenance SQL preview showing a statement the app never runs. (#2726)
- `[` in a SQL Server filter value read as a wildcard.
- Non-ASCII text turned into `?` by Copy as INSERT, Copy as IN, compare scripts and column defaults on SQL Server.
- Structure tab offering column, index and constraint edits that views and materialized views refuse. (#2726)

### Security

- TablePlus connections set to VERIFY-IDENTITY or VERIFY-FULL imported with TLS turned off.
- BigQuery Google sign-in accepting an authorization response without PKCE or a state check.
- PostgreSQL sessions inheriting `standard_conforming_strings = off`, which let a backslash break out of any quoted literal.
- PostgreSQL catalog, comment and password literals escaped by quote doubling alone, which a backslash can break out of. (#2726)
- An MCP token without Full Access approving its own write and skipping TablePro's confirmation dialog.

## [0.73.0] - 2026-09-09

### Added

- VoiceOver navigation of the ER diagram, table by table and column by column, with each table's joins. (#2692)
- Column type, nullability and default changes for SQLite, libSQL and Cloudflare D1, checked against dependent objects.
- Column rename and drop alongside a foreign key change in one save.
- Foreign key add, remove and edit for SQLite, libSQL and Cloudflare D1, applied as a reviewed table rebuild.
- Real constraint names for SQLite foreign keys, in place of a positional placeholder.
- Menus of the connection's own tables and columns for a foreign key's Columns, Ref Table and Ref Columns.
- The reason Create Table is unavailable, next to the button.
- Menu of the engine's own default values on the Structure tab's Default cell, including a Custom editor. (#2688)
- Row-number gutter held at the left edge of the data grid when the table is scrolled sideways. (#2664)
- `Shift+Space` to widen the grid selection to every row it touches. (#2664)
- Table name proposed from the file name when an import creates the table, with a warning when the name is taken.
- Copy To across database engines, with every type approximation listed before the copy runs. (#1491)
- Per-table `WHERE` and row limit in Copy To. (#1491)
- Server-side `INSERT … SELECT` when a copy's two sides are one connection. (#1491)
- Tunnel Command transport, with `kubectl port-forward` and `aws ssm start-session` presets. (#2520)
- Bar chart column in the EXPLAIN tree, with a Metric menu for self cost, self time and row counts. (#2633)
- Database type change from inside the connection editor.
- The reason Save is unavailable, next to the Save button in the connection editor.
- Approval setting for MCP connection access, with the list of approved connections and a Forget action. (#2640)
- Typesense driver plugin, with collection browsing, document editing and a REST request console. (#2629)
- Export, Delete and Empty for a Typesense collection. (#2629)
- Typesense API keys in Users & Roles, with the collections and actions each key holds. (#2629)
- Server Dashboard metrics for Typesense, from `/metrics.json` and `/stats.json`. (#2629)
- Encoding and byte order mark options for CSV export, with a warning naming what the encoding dropped. (#2534)
- Indexes in an SQL export, written after the data. (#2492)
- Image preview beside the source for a cell holding SVG or a raster image. (#2535)
- DuckDB backup and restore, as one `.duckdb` file or a folder of Parquet. (#2485)
- Table picker in Backup Dump, everything selected by default. (#2485)
- Backup of several databases into one folder, one file each. (#2485)
- Back Up… on a database selection in the connection tree. (#2485)
- Assistant as its own pane, with View > Show Assistant and `Cmd+Option+A`.
- Inspector fields with the column name and type on one line and the value at full width below.
- A BLOB too large to edit whole marked read-only in the inspector, in place of an editable first 10 KB.
- Always-visible value menu on every inspector field, with `Ctrl+Option+N` for NULL and `Ctrl+Option+D` for DEFAULT.
- Tab and Shift+Tab between inspector fields.
- Field search and an edited-fields-only filter in the inspector.
- Table and row position at the top of the inspector.
- Safe Mode, Session Context and Schema submenus in the Database menu.
- Show Tables and Show Favorites in the View menu.
- Running indicator on the editor tab whose query is executing.
- Sort direction setting for the data grid, applied to the default row sort and the first header click. (#2665)
- Transport activity for an SSH tunnel or SOCKS proxy: throughput in the toolbar, bytes in the connection switcher.
- Release File Lock on the Database menu and the connections strip, for a DuckDB connection. (#2518)
- Per-connection idle release for DuckDB and MySQL, after a set number of idle minutes. (#2518)
- Open the File Read-Only option for DuckDB, letting several processes share one file. (#2518)

### Changed

- Zoom ladder for both diagrams, stepping 5, 10, 25, 33, 50, 67, 75, 100, 150, 200 and 300 per cent. (#2692)
- Fit to Window at whatever scale the diagram needs, instead of stopping at 25%. (#2692)
- Connection editor rebuilt around a four-section sidebar, in place of up to eleven panes.
- One Connect via picker for the five transports, in place of five Enable switches.
- Save, Cancel and Test Connection on a bottom action bar instead of the titlebar.
- `Use ~/.pgpass` below Username rather than above it.
- Tab moves focus out of Startup Commands and Pre-Connect Script instead of inserting a tab.
- SQL export writes a materialized view's indexes once the view exists. (#2492)
- Backup Dump as one sheet with scope, format and destination, in place of a picker with a save panel over it. (#2485)
- Inspector shows the selected row as Fields or JSON, with AI Chat moved out of its tab strip.
- Structured inspector values expand in place instead of replacing the whole pane.
- Object tree context menu regrouped into four groups by intent, with the connection-wide commands off object rows.
- Back available with unsaved edits, asking to discard them, in place of standing down until they were saved.
- View Options as a control in the sidebar's filter row, in place of an entry on every context menu.
- View ER Diagram and New View on the object tree's empty-area menu only.
- Keyboard shortcuts shown on sidebar context menu items that have a menu bar equivalent.
- Toolbar rebuilt around five icon-only groups, with a centred connection and container control.
- Query duration and Stop in the results status bar, in place of the centred toolbar readout.
- Safe Mode as a toolbar menu whose icon follows the level.
- Window subtitle dropped, with the container named in the toolbar instead.
- Toolbar arrangements reset once, to the new default set.

### Fixed

- Half the ER diagram left unpainted at its fit-to-window zoom, and the query plan's arrows gone below 50%. (#2692)
- A table's relationship with itself drawn underneath the table, hiding a `manager_id` style foreign key. (#2692)
- Table dragged past the ER diagram's top-left corner disappearing, with the position saved. (#2692)
- ER diagram back at 100% in the top-left corner after leaving its editor tab and returning. (#2692)
- "Unsupported schema operation" when adding a foreign key to a SQLite, libSQL or Cloudflare D1 table.
- Add and Remove offered on the Foreign Keys tab for engines that cannot edit foreign keys.
- Incomplete foreign keys, indexes and columns reaching the database on Save.
- Rows silently renumbered by a SQLite column reorder on a table with no integer primary key.
- A modified index or foreign key re-created before the columns it covers are added.
- Condition dropped from an index added on SQLite, libSQL and Cloudflare D1, turning a partial index into a full one.
- Foreign keys and indexes dropped from a new table when their name was left blank.
- Foreign keys never created with a new table on Snowflake and Teradata.
- Indexes never created with a new table on SQLite, libSQL, Cloudflare D1, ClickHouse, Snowflake, Trino and Teradata.
- Constraint name discarded from a foreign key on SQLite, libSQL and Cloudflare D1.
- Invalid `REFERENCES table ()` from a foreign key that named no referenced columns.
- Referential actions the engine rejects offered on the Foreign Keys tab.
- Foreign key resolved against the wrong schema on SQL Server.
- Auto-increment column not made the primary key on SQLite.
- Create Table tab closed without a prompt when it held only indexes or foreign keys.
- `Cmd+Z` doing nothing in the Create Table tab.
- Column defaults quoted into string literals, from `gen_random_uuid()` to `NOW()` to `nextval(...)`. (#2688)
- A MySQL expression default rewritten as a string on any edit to the same column. (#2688)
- A ClickHouse MATERIALIZED or ALIAS column turned into a plain DEFAULT column by an edit to its comment. (#2688)
- Default and Auto Inc cells on Cassandra and ScyllaDB, which CQL has no way to express. (#2688)
- Default cell on Trino, whose generated DDL never carried one. (#2688)
- Column defaults exported from an ER diagram as quoted strings, including `SYSDATE` and `X'0102'`. (#2688)
- MySQL numeric, `BIT` and binary defaults quoted, which rejected `b'1'` and turned `0x61` into text. (#2688)
- `DEFAULT CURRENT_TIMESTAMP` read back from MySQL 8 as `(CURRENT_TIMESTAMP)`. (#2688)
- An expression default written without the parentheses MySQL requires, on a copy from MariaDB. (#2688)
- A bare keyword default such as `session_user` carried unquoted into a copy to another engine. (#2688)
- Missing default badge in the enum cell menu on MySQL. (#2688)
- SQL Server dropping a column's `DEFAULT` constraint on a type or nullability change and never re-adding it. (#2688)
- A ClickHouse MATERIALIZED, EPHEMERAL or ALIAS column converted by setting a default on it. (#2688)
- `%h` and the other `~/.ssh/config` tokens reaching the connection as literal text. (#2687)
- Trailing comments on a `~/.ssh/config` line kept as part of the value. (#2687)
- `Host` blocks matched against a substituted `HostName` rather than the host as typed. (#2687)
- `%p` and `%r` left unexpanded in a `Match exec` command. (#2687)
- `Match !host` and the other negated `Match` criteria matching every host. (#2687)
- `Include` lines naming more than one file reading none of them. (#2687)
- `Include` inside a `Host` block applying to every connection. (#2687)
- The same file included from a second `Host` block contributing nothing. (#2687)
- `Match final` overriding values earlier blocks had already set. (#2687)
- `IdentityFile` entries from earlier blocks dropped by a later `Match` block. (#2687)
- Comma-separated `Host` patterns treated as a list, which `Match host` alone accepts. (#2687)
- A `Match exec` command that ignores `SIGTERM` hanging the connection. (#2687)
- Whole-result copy after Select All ignoring the 50,000-row clipboard limit. (#2667)
- Row-gutter geometry observer left registered every time a data grid was rebuilt. (#2667)
- A jump host's own `ProxyJump` not being followed, leaving a chained bastion unreachable. (#2687)
- The SSH server and jump hosts missing from the confirmation for a database link. (#2687)
- The SSH username and jump hosts missing from the connection import sheet. (#2687)
- Unsaved cell edits discarded without asking when a column was hidden, shown or reset. (#2667)
- Edited values left on screen with nothing tracking them after discarding to change a value filter. (#2667)
- Discard prompt on applying a value filter that changes nothing. (#2667)
- Unsaved cell edits following the row that took their place after a per-column value filter changed. (#2667)
- Undone cell edits coming back after switching tabs. (#2667)
- Find bar showing another tab's search term, over this tab's match count. (#2667)
- Cell selection cleared by Select All. (#2667)
- Scroll and accessibility observers left registered every time a data grid was rebuilt. (#2667)
- Grid row and cell selection lost on switching editor tabs, result view modes, or moving a tab to a new window. (#2667)
- Connection and database choosers opening between the two toolbar capsules instead of under the one that was pressed.
- Raw DuckDB driver text in place of the name of the app holding a locked database file. (#2518)
- DuckDB instance and its worker threads leaked by every failed remote connection attempt.
- MySQL statement replayed outside the transaction it was run in after the server dropped the connection.
- Query timeout lost after a MySQL reconnect.
- Toolbar commands pushed into the overflow menu at 1200pt by a centred item that could not shrink.
- Container chooser opening over a session the health monitor had given up on.
- No way to change a Snowflake warehouse or role once the window narrowed enough to clip the connection group.
- Blank Connection and Status tiles in Customize Toolbar.
- Stop advertising the old key after Cancel Query was rebound.
- Row count and row inspector reporting one row while Delete and Copy act on every row a cell drag covers.
- Cell selection collapsing to the first column or the first row when a drag left the grid past the last one.
- Cell selection, copy and paste using columns the pointer never crossed once a column had been reordered or hidden.
- Default row sort drawn on a column header as though it had been clicked.
- First click on an already default-sorted column skipping straight to descending.
- Don't Sort undone by the default row sort on the next load of the table.
- Sort fired by a column-header drag the user dropped back where it started.
- Shift-clicked second sort column lost when the tab was reused for another table.
- Saved sort dropped on relaunch when its column was hidden.
- Sort marker moved onto another column after a query returned different columns.
- Sorted column silent to VoiceOver.
- Sort chevron left on a column after Cancel on Discard Unsaved Changes.
- Move Column Up and Down dimmed on the Structure tab after Don't Sort.
- Order lost by an MCP `browse_table` sorting on a column outside its `columns` list.
- Query Live Activity still counting up on the iOS Lock Screen and Dynamic Island after the app was quit mid-query.
- Stop leaving an iOS MySQL or Redis query running, with the spinner and the Live Activity stuck behind it.
- A stopped iOS query recorded in Query History as successful, including a write that streamed no rows.
- Query Live Activity marked interrupted while an iOS query longer than five minutes was still running.
- Connection screen stuck on Connecting for good after a cancelled connect on iPhone and iPad.
- Edited connection host, port or credentials ignored until relaunch on iPhone and iPad.
- SSH tunnel handshake with no timeout on iPhone and iPad, against a server that accepts TCP and then stalls.
- Export and Transfer To preselecting a same-named table from another schema, or nothing at all.
- Delete queuing a table drop from the menu bar with none of the confirmation the sidebar asks for.
- Truncate Table offered from the menu bar for a view, which the server then refuses.
- Truncate offered on a sidebar selection that mixes a table with a view.
- Import sheet clearing a table without confirmation on a connection set to confirm destructive statements.
- Empty destination table picker in the import sheet, with no message and no retry, when the table list failed.
- Connection with two transports enabled reaching the database directly, with neither transport applied.
- Object list unchanged after toggling Show object icons or Show object comments in Settings.
- Delete Connection missing from the connection editor since 0.39.0.
- Continue dimmed after filtering the database chooser down to one driver.
- Down arrow not reaching the list from the database chooser's search field.
- VoiceOver reading a database chooser row's icon before the driver's name.
- Animations that played through the Reduce Motion setting when removing a jump host or copying DDL or a query plan.
- Icon-only controls with no VoiceOver name or tooltip in the date picker, row inspector and slash command settings.
- Inspector picker reading NULL after setting a value on a NULL column, including on every new row.
- Edits typed into a hidden inspector field while the JSON view is showing, committed by a later save.
- Set NULL, Set DEFAULT, Set EMPTY and SQL functions offered on a PHP-serialized field they cannot round-trip.
- Reconnecting or switching connection replacing a connection's remembered Inspector or Assistant choice.
- Assistant staying on screen and usable after AI features are turned off.
- Inspector opening in place of a remembered Assistant when a connection restores its session.
- Auto-show inspector on row select closing the Assistant on every grid click.
- Explain with AI and Optimize with AI enabled, and doing nothing, with AI features off.
- Tab trapped inside the inspector's field list with no way back to the search field.
- Column type missing from inline inspector rows on a read-only result.
- Inspector picker reading NULL for a multi-row selection whose values differ.
- Structure inspector drawing the Name and Type fields in two different fonts.
- Primary key, foreign key and edited markers silent to VoiceOver in the inspector.
- Inspector showing the last table's statistics on a tab with no table.
- Auto-show inspector on row select doing nothing on a query tab.
- Inspector ignoring a column's display format, showing raw where the grid showed JSON or PHP.
- AI conversation history read from disk on every connection window, with the assistant never opened.
- `is_connected` reported as true over MCP for a connection that had stopped answering.
- Cost badge on every plan node of a query ending in `LIMIT`, where the share it reads could exceed 100%. (#2633)
- Green "low cost" badge on plans that report no cost at all, such as SQLite and ClickHouse. (#2633)
- Empty Cost, Rows and Actual Time columns in the EXPLAIN tree for engines that report none of them. (#2633)
- `Workers Launched: 0` missing from a plan node's details while `Workers Planned` was shown. (#2633)
- MySQL plans pricing the wrapper query block above every table it contains. (#2633)
- SQL `IN`, `AND`, `OR`, `NOT`, `BY` and `ON` in the editor's plain text colour. (#2634)
- SQL built-in type names, `ASC`, `DESC` and function calls unhighlighted in the editor.
- SQL numbers, `TRUE`, `FALSE` and `NULL` in the string colour.
- No syntax highlighting at all in the MongoDB and Elasticsearch query editors.
- JavaScript `locals` and `tags` queries that failed to compile against the bundled parser.
- JSON `true`, `false` and `null` unhighlighted in the row inspector and the JSON viewer.
- Operator and Function theme colours with no effect on the editor.
- MCP access prompt with no setting to turn it off, and hidden entirely with AI features off. (#2640)
- MCP access prompt discarding an answer given more than 30 seconds after it appeared. (#2640)
- MCP access prompt returning every 30 minutes, and after each rotation of the bundled bridge's credential. (#2640)
- Repeated MCP access prompts when a client retried a call the user had just denied. (#2640)
- Destructive-operation consent reaching an elicitation-capable MCP client as an internal error instead of a prompt.
- `ai_policy` in `list_connections` reporting `askEachTime` whatever the app-wide default was.
- Quote menu in the CSV export options untranslated in every localized build. (#2534)
- Line feed instead of the chosen line ending on the table comment of a multi-table CSV export. (#2534)
- Indexes missing from an SQL export on SQLite, LibSQL, Cloudflare D1, SQL Server, Oracle, Dameng and Cassandra. (#2492)
- DuckDB expression index exported as invalid SQL. (#2492)
- DuckDB index whose name contains "primary" reported as the table's primary key and left out of its DDL. (#2492)
- PostgreSQL index left out of an export when a check constraint on the same table shared its name. (#2492)
- PostgreSQL materialized view exported as a `CREATE TABLE`. (#2492)
- `DROP TYPE` and `DROP SEQUENCE` in an SQL export with Drop unticked. (#2492)
- Oracle and ClickHouse views exported as a bare `SELECT` with no `CREATE VIEW`. (#2492)
- Bare `;` written for an object whose definition the server would not return. (#2492)
- SQL Server reporting every index as clustered. (#2492)
- Unique constraints missing from a SQL Server, Oracle and Dameng `CREATE TABLE` in an SQL export. (#2492)
- ClickHouse materialized view exported as an ordinary view. (#2492)
- Backup Dump and Restore Dump unusable on SQLite, with an empty database list and a dimmed confirm button. (#2485)
- libSQL backup writing an empty 52-byte file and reporting success. (#2485)
- Restore Dump asking every engine for a file `pg_dump` wrote. (#2485)
- Cancel doing nothing while a backup's size estimate ran. (#2485)
- Backup size estimate queueing behind a query tab's own work and joining its open transaction. (#2485)
- A narrowed PostgreSQL dump matching nothing when a table name held a capital, a dot or a wildcard. (#2485)
- Redis and Valkey ACL users without permission to run `PING` refused at connect and dropped by the health check.
- Redis database index ignoring the `dbN` spelling the driver itself publishes.
- A Sentinel that rejected the credentials reported as unreachable.
- A failed Redis reconnect leaving the connection marked live, with every later command reporting it as not connected.

### Security

- Redis and Valkey connections signing in as the default user when a username was typed with an empty password.
- Redis connections on iOS reported as successful without a single command reaching the server.

## [0.72.0] - 2026-09-04

### Added

- Types section in the sidebar for PostgreSQL enums, composites, domains and ranges, with enum label editing. (#2484)
- User-defined types in the structure editor's type picker. (#2484)
- `list_types` MCP tool.
- Value picker on a foreign key cell, listing rows from the referenced table with a label beside the key. (#2511)
- Breakdown of a query's time into server, first row and transfer, behind the toolbar's duration readout. (#2503)
- Exclude the AUTO_INCREMENT counter and Exclude DEFINER clauses in the SQL export, both on by default. (#2516)
- Jump to Column in the grid, a fuzzy search over the result's columns with their type and position. (#2495)
- Views, routines, triggers, user-defined types and privileges in the export tree, grouped by kind. (#2618)
- Per-table `WHERE`, row limit and column subset in the export tree. (#2618)
- Insert mode for SQL exports: skip, replace or update rows that already exist. (#2618)
- Split a SQL export into numbered parts at a chosen size. (#2618)
- Read every table at one snapshot during a SQL export. (#2618)
- Backup Dump and Restore Dump, driving `pg_dump`, `mysqldump`, `mongodump` and `sqlite3`. (#2618)
- Backup and restore for SQL Server through SqlPackage. (#2618)
- Transfer To, copying table rows straight into another open connection with no file in between. (#2618)
- NDJSON layout for JSON exports, one row per line. (#2618)
- Saved export selections, reapplied from the export tree's bookmark menu. (#2618)
- Save Report on an import that skipped rows, listing each one's line and error as CSV. (#2618)
- Markdown, HTML and XML export. (#2618)
- Parquet export, through a plugin installed from Settings > Plugins. (#2618)
- XLSX import, reading the first worksheet of a workbook. (#2618)
- Server-Side Export for Oracle, Snowflake and BigQuery, unloading to a server directory, stage or bucket. (#2618)
- MySQL events and PostgreSQL sequences in the export tree. (#2618)
- Connection groups in Switch Connection, with `Cmd`-click to open a saved connection in a new window. (#1311)
- AppleScript dictionary for connections, tabs, results and the grid selection. (#2512)
- AppleScript source in the history drawer's filter and its own notification toggle. (#2512)

### Changed

- Export, Transfer and Server-Side Export sheets resize, and the export object tree takes the extra room. (#2618)
- Cancel sits beside the action button in the export, transfer and server-side export footers.
- PluginKit ABI 21, additive: existing plugins keep loading.
- Query Insights ranks on the time the database spent rather than on elapsed time. (#2503)
- Export summary reports the warnings an export produced, instead of a bare "Export completed". (#2517)

### Fixed

- PostgreSQL identifier quoting in a SQL export of query results from any other engine. (#2630)
- Backslashes left unescaped in a SQL export of query results, silently altering the values.
- `DROP ... CASCADE` written for engines that reject it, SQLite and SQL Server among them.
- `DROP TABLE` naming the source table in a query-results export that writes no `CREATE TABLE`.
- Snowflake string literals escaped without their backslashes, in the editor and in exports.
- Restore Dump overwriting a database with no confirmation.
- Stopping an import applying at once, while stopping an export or a backup asks first.
- Progress bar stuck at zero and an "N/0 rows" label for the whole of a streaming query export.
- Checkboxes, pickers and text fields across the import and export sheets unnamed to VoiceOver.
- Import plugin options kept after cancelling the row importer, `Delete existing rows` among them.
- Escape not dismissing the export and import result alerts.
- A stopped import closing its progress sheet without saying what had already run.
- A failed restore leaving a partly-restored database without saying so.
- Oracle server-side export reported as written when the Data Pump job had only been started.
- Import stuck on a file that will not parse, with the parser's message as placeholder text.
- Backup save panel and password warning landing on whatever window was frontmost.
- DuckDB aggregate, JSON and Parquet functions failing on a Mac that cannot reach `extensions.duckdb.org`. (#2626)
- Last line of a helper process's output lost when it exits right after writing it.
- Structure and trigger edits committing or rolling back a transaction left open in a query tab on the same connection.
- Composite, range and extension-typed PostgreSQL columns labelled `ENUM(…)` in the structure editor.
- Columns of a PostgreSQL enum created during the session shown as text until the next reconnect.
- Sidebar routines, triggers and types from the previous database after switching while it was still loading.
- Silent fallback order when foreign keys between the exported tables form a cycle. (#2517)
- Foreign keys declared twice in a SQL export, or written as an `ALTER TABLE` the engine rejects. (#2517)
- Foreign keys missing from Redshift's reconstructed `CREATE TABLE`.
- New group discarded without a word when the connection form's picker could not save it. (#1311)
- Group created in one window missing from another until relaunch. (#1311)
- Wrong connection moved when dragging a list that holds a favorite or an active tag filter. (#1311)
- Crash opening the connection list after two Macs moved two groups inside each other. (#1311)
- Every saved group lost when one unreadable entry stopped the whole list decoding. (#1311)
- New tag discarded without a word when the name was already taken.
- Every saved tag replaced by the preset list when one unreadable entry stopped the library decoding.
- Tag created in one window missing from another until relaunch.
- Two Macs re-uploading the whole tag library to each other after a single tag changed.
- Connections, groups and tags from another device dropped for good when the store could not be written.
- Two Macs re-uploading the whole group list to each other after a single group changed. (#1311)
- Deleting a group that a broken sync left in a loop also deleting the group it pointed at. (#1311)
- "Operator does not exist" from a text filter on a PostgreSQL uuid, enum, number, date or json column.
- "Function lower does not exist" from an ignore-case filter on a PostgreSQL column that is not text.
- Is empty filter on a PostgreSQL array column.
- MongoDB collection named like a `db` method, such as `stats` or `version`, failing to open, save or export.
- Row count missing after a MongoDB raw filter written in shell syntax.

## [0.71.0] - 2026-09-02

### Added

- Comparisons button in the Compare & Sync toolbar, listing every saved comparison.
- Save Comparison… in the Compare & Sync toolbar and under Database > Compare.
- Select > All and Select > None in the structure results pane.
- Whole-schema index and table metadata reads on the driver protocol.
- Script that checks the SQLite whole-schema reads against the per-table ones.
- Middle-click on a tab to close it. (#2595)
- Text in Display As for binary columns. (#2599)
- Smart value detection for binary columns holding UTF-8 text. (#2599)
- Find covering binary columns that a display format renders as text. (#2599)
- Launch trace in Instruments' Points of Interest, and `TABLEPRO_LAUNCH_TRACE=1` for the same table on standard error.
- Identity File on SSH Agent connections, and `IdentitiesOnly` from `~/.ssh/config`. (#2601)

### Changed

- Compare & Sync reads a whole schema in a few queries, and reads both sides at once.
- Data mode lists the tables both sides share as soon as a pair is chosen.
- Apply… builds the script when there is not one.
- Saved comparisons set both endpoints, and list whatever pair is on screen.
- Compare & Sync reopens on the source, target, mode and options it last held.
- Table collation on MySQL, previously never read.
- PluginKit ABI 20. Every registry plugin needs rebuilding before or with this release.
- Cold launch to a usable window, 470ms down to 260ms.
- Half-second grace before a connect, schema or query progress indicator appears, and a minimum time on screen.
- Window chrome stays put through a connect that finishes inside that grace, instead of collapsing and reopening.
- Plugin signature checks run after the first window rather than on the launch thread, at 13ms each.
- One gate in front of every path that loads a plugin's executable, enabling one included.
- Stale `cloudflared` and `cloud-sql-proxy` cleanup waits for the process to exit before a connection reuses its port.

### Fixed

- Generated column expressions missing from MySQL's whole-schema column read.
- Generated columns missing entirely from SQLite's whole-schema column read.
- PostgreSQL index reads matching a table name in every schema rather than the one asked for.
- Unreachable hazard allowances in the Apply sheet.
- Compare & Sync toolbar naming the old pair after a saved comparison was loaded from Options.
- A failed whole-schema trigger read counting as a schema with no triggers.
- Compare & Sync publishing one pair's results after the pickers moved to another.
- Clicks and hovers in the scrolled tab strip's edge padding landing on a tab clipped off the edge.
- SSH Agent auth offering every key the agent holds, exhausting the server's `MaxAuthTries`. (#2601)
- Crash when opening CSV and TSV files on macOS 27. (#2600)

## [0.70.0] - 2026-09-01

### Added

- JSON tab in the inspector, showing the selected row as JSON, with Show Row as JSON on a row's right-click menu.
- Foreign key expansion in the JSON tab, fetching the referenced row on click, five levels deep.
- Filter field in the JSON tab, taking text or a regular expression in slashes.
- Always Expand Foreign Keys in the JSON tab, off until turned on.
- JavaScript shell for MongoDB queries, with mongosh's `db` API, cursors, variables, functions and `print`.
- Per-connection MongoDB shell state, carried from one statement to the next.
- Cursor method autocomplete after `find()` and `aggregate()`.
- Copy To and Duplicate Database, carrying structure, data or both to any connection. (#2487)
- Search in the connection, database and schema picker that Copy To and Compare & Sync share. (#2487)
- Move Column Up and Move Column Down on a column's right-click menu, with the reason where the engine cannot. (#2479)
- Copy on a column's right-click menu in Structure, for the cell under the pointer.
- `Up` and `Down` while editing a cell, moving the editor to the same column of the row above or below. (#2569)
- Tab rows in Settings > General > Tabs, wrapping the strip instead of scrolling it. (#2438)
- Autoscrolling while dragging a tab past the end of the strip. (#2438)
- Move Tab to New Window on a tab's right-click menu, and by dragging a tab out of the strip. (#2438)
- Column reorder by dragging on ClickHouse and Oracle. (#2479)
- Column reorder on PostgreSQL, SQLite, libSQL, Turso and Cloudflare D1, through a previewed table rebuild. (#2479)
- Recognition of SQLite and DuckDB databases by their contents, whatever they are named. (#2476)
- `.parquet` files in Finder's Open With, read through DuckDB. (#2476)
- Prompt to install the driver a file needs, before the file opens. (#2476)
- Korean, Turkish, Vietnamese and Chinese for the 742 untranslated strings, and for the document kinds Finder shows.

### Changed

- MongoDB statements split as JavaScript rather than at every semicolon.
- MongoDB editor diagnostics report JavaScript syntax errors rather than unsupported method names.
- Editor tab presses handled by AppKit rather than SwiftUI gestures. (#2438)
- Connection-first labels with the database or schema on a second line in the connections strip. (#2550)
- Column reorder withheld, with the reason on the row number, where the engine cannot change column order. (#2479)
- File > Open File… as an app command over every file TablePro reads. (#2476)

### Fixed

- Row inspector lag on hover, on a tab switch and on every keystroke, from re-parsing each field's value.
- The data grid's row commands on a column's right-click menu in Structure, when the column was already selected.
- Wrong keyboard shortcuts shown beside Copy Name and Duplicate in the Structure right-click menu.
- Plugin download reporting no progress at all when a connection or a file needs a driver installed.
- Parse error on any MongoDB filter written in shell syntax, such as `db.orders.find({status: 1})`.
- MongoDB `.sort()` and `.projection()` silently ignored when written with unquoted keys.
- Tab drag doing nothing, about one drag in seven. (#2438)
- Tab drag released on a neighbour's exact centre leaving the order unchanged. (#2438)
- Compare & Sync unable to drop an overloaded PostgreSQL routine, or any trigger.
- PostgreSQL sequence DDL naming the schema it was read from, in SQL export and the structure editor.
- Half-composed input method text saved and left behind when `Tab` moved the cell editor.
- Cell editor opening off screen when `Tab` wrapped onto a row below the visible ones.
- Cell cursor left on the old column after `Tab` carried the editor to the next one.
- Every data grid switching to its accessibility layout after one `Tab` press, with no assistive app attached.
- Crash loop on every launch after resizing a column on a database with a long file path, with iCloud sync on. (#2575)
- SSH Agent auth prompting for a private key passphrase instead of reporting that the agent was never reached. (#2583)
- "SSH password rejected" on an SSH connection that has no password, when the server offers no keyboard-interactive.
- NULL pre-filled into an identity column on Add Row, failing the insert on PostgreSQL. (#2588)
- No "Default" in a cell's Set Value menu for an identity column. (#2588)
- Duplicate Row copying an identity column that is not the primary key. (#2588)
- Editing a `GENERATED ALWAYS AS IDENTITY` cell, which the server rejects on save. (#2588)
- Generated and identity columns editable again after a tab switch or a refresh that reused cached metadata.
- A new row of nothing but server-assigned columns silently dropped from the save.
- `OVERRIDING SYSTEM VALUE` and `setval` in a SQL export of a SQL Server database.
- PGlite `$$` bodies split at their inner semicolons, from treating PGlite as a generic SQL dialect.
- Paste, Fill Column and the row inspector staging an edit to a column the server owns. (#2588)
- A rerun answered from cache adopting another pinned result's column metadata. (#2588)
- Add Row and Duplicate Row offered before a table's schema has loaded. (#2588)
- Missing `SET IDENTITY_INSERT` around a SQL Server table's rows in a SQL export. (#2588)
- Row inspector editing a column the driver marks immutable, such as MongoDB's `_id`.
- Add Row and Duplicate Row inert for good on a result the user switched away from while its schema was loading. (#2588)

## [0.69.0] - 2026-08-27

### Added

- Restore Previous Values in the Edit menu, taking back a save that already committed. Starter license. (#2107)
- Data Rewind settings in Settings > Data & Results, with an off switch and Clear Saved Changes.
- Restore Previous Values in the toolbar's Table Actions group.
- Rebindable Find shortcut in Settings > Keyboard, for giving `Cmd+F` to the filter bar instead.
- Constraints tab in the structure editor, listing check constraints with their expression. (#2478)
- Generated and Expression fields on the column row, with a stored or virtual choice. (#2478)
- `check_constraints` and `generation_expression` in the MCP `describe_table` response.
- Remote File pane for SQLite, opening a read-only copy of a database that lives on an SSH server. (#2474)
- Rename on a table's right-click menu, editing the row's label in place. (#2482)
- Rename Database and Rename Schema on the sidebar's container rows, where the engine has them. (#2482)
- Turso in the New Connection picker as an engine of its own, offered before the libSQL plugin installs.

### Changed

- Editor tabs drawn as a segmented tab picker rather than in Liquid Glass, on every macOS version. (#2439)
- A connection opens full screen on iPhone and iPad, with its four sections in a sidebar on iPad. (#2544)

### Fixed

- Column charset and collation lost when reordering a MySQL column by dragging its row.
- Free-text cells for foreign key actions and index types in Create Table, where Structure shows a menu.
- A generated column comparing equal to a plain one in Compare & Sync.
- Empty Indexes, Foreign Keys or DDL tab, with no error, when the structure read fails.
- Connections strip absent from a window whose selected connection has nothing to show, when Show Connections is off.
- Switch Connection disabled, in the Database menu and the toolbar, while the selected connection is disconnected.
- One floating switcher panel per connection in a window, each centred on the same point.
- Leaked socket on every SSH Test Connection against a server reached without jump hosts.
- Leaked listening port, socket and session each time an SSH tunnel died from sleep or a dropped network.
- Selection highlight missing from part of a long selection after scrolling back up to it.
- Editor not scrolling to follow a selection extended past the edge of the viewport.
- Find highlight and the run band covering only the first line of a match that spans several lines.
- Nothing selected when double-clicking `=`, `<`, `>` or any other SQL operator.
- Shift+Arrow extending the wrong end of a selection made by dragging.
- Selection starting a few characters away from the press point on a quick drag.
- A pause before the pointer responds when pressing inside selected text.
- Shift+double-click and Shift+triple-click doing nothing.
- Drag-select scrolling faster on a mouse than on a trackpad, and stalling mid-drag.
- Statement selection with `Option+Shift+Down` leaving the highlight behind.
- No arrow-key movement or Shift+Arrow selection in the JSON, DDL and SQL preview editors.
- Explain with AI acting on the previous selection after a right-click somewhere else.
- Selection painted in the accent colour in a window that is not the active one.
- Selection bounds reported to VoiceOver covering only the first line, and no announcement when the selection moved.
- An abandoned editor tab drag reordering the strip anyway, and keeping that order across relaunch.
- An editor tab reorder stopping partway when the pointer strayed a couple of points off the track.
- Text dropped on the editor tab strip reported as accepted and then discarded.
- An editor tab left faded and the strip's separators hidden after a cancelled drag.
- Size All Columns to Fit slowing down with the square of the column count.
- Column-resize cursor over the leading edge of the data grid header, where there is no divider to drag.
- A data grid shortcut bound to `Cmd+G` silently taking the key from Find Next, with no conflict warning.
- Stale cells after fitting, hiding or reordering a data grid column on a result narrower than the window. (#2446)
- A shortcut recorded with only Option or Shift beeping with no reason given, against docs that said it would work.
- A rebound shortcut silently killing Quit, Minimize, Hide, Settings, Show Toolbar or Enter Full Screen.
- `Ctrl+Cmd+J` accepted in Settings > Keyboard while the SQL editor kept it for Jump to Definition.
- Autocomplete keeping an earlier prefix's ordering after the typed word becomes an exact match. (#2444)
- Whole MySQL and MariaDB result set fetched before a capped query returned its first rows. (#2427)
- KILL sent to a different server when a MySQL or MariaDB connection's host is spelled `localhost`.
- Stop on a MySQL or MariaDB connection freezing the app for up to five seconds when the server stopped answering.
- A MySQL or MariaDB read re-run after a dropped connection, advancing a sequence or taking a lock twice.
- Save reporting the number of statements it ran as the number of rows it changed.
- An edit or a delete on a table with no primary key changing every identical row. (#2107)
- The same statements committed twice when Cmd+S is pressed again during a slow save.
- Switching tabs during a save clearing the edits of the tab switched to, and re-running its query.
- Placeholder SQL with no values in the Safe Mode confirmation and the authorization prompt.
- Deleting one row of a pasted batch dropping the other rows, or saving them with another row's values.
- Undoing the deletion of a new row putting its values in the wrong columns.
- Undoing a cell edit reverting the wrong row while a column filter is active.
- A save that deletes a row and reuses its unique value failing on the constraint.
- "Ignore foreign key checks" doing nothing on SQLite, libSQL and Cloudflare D1.
- A save reported as failed on an engine without transactions after some statements had been written.
- Keep Open for a preview tab, by double-clicking it in the tab strip or from its contextual menu. (#2436)
- Kafka driver plugin: topics in the grid, consumer group lag, and KafkaQL for seeking and producing. (#2419)
- Active editor tab indistinguishable from the inactive ones in light appearance. (#2439)
- Active editor tab drawn darker than its track on macOS 27, and inverting when the window lost focus.
- Editor tab selection changing with the desktop picture behind the window.
- Editor tab strip tests reporting four appearances while running plain Aqua and Dark Aqua twice.
- Icon cut off the entry at the top of a scrolled connections strip. (#2452)
- Connections strip not scrolling to the entry you switch to.
- Background connections stuck on the session preparation screen after connecting. (#2545)
- Blank sidebar, grid and inspector on a connection opened into a window that was already on screen.
- Connections strip hidden, and its switch commands disabled, whenever the connection on screen was disconnected.
- Rows, tabs and an enabled toolbar over a connection the connections strip already showed as failed.
- Reconnect doing nothing on a connection whose automatic reconnect had already given up.
- Health monitor waking every 30 seconds for the life of the app after it stopped trying to reconnect.
- Choosing a connection from the connection list re-fronting its window without switching to it.
- Grid cells left at their old column positions until the next click, after any column geometry change. (#2449, #2446)
- The row-number column draggable out of first place, which walked it to the far right on the next refresh.
- A time entered into a date cell discarded when the stored value carried no time.
- A timestamp with an offset showing one day in the grid and another in its date picker.
- Opening a date picker and confirming without changing anything rewriting the cell.
- Cell overlay appearance test failing at random when its window was released before the appearance changed.
- A reordered column snapping back on the next refresh in the Structure tab and in query results.
- Double-clicking a cell editing the wrong row, after deleting one of several rows added in the same session.
- VoiceOver reading a cell's value under a different row's number after such a delete.
- Snowflake `DATE`, `TIME` and `TIMESTAMP_*` cells showing the raw epoch number the server sends. (#2454)
- Snowflake `BINARY` cells showing the hex of their hex, which the hex editor then wrote back.
- A date cell the app cannot read opening a picker set to today, which overwrote the value on OK. (#2454)
- Snowflake reporting no rows changed for an `UPDATE` or `MERGE`, and misreading a `number of rows` column.
- A database switch moving both windows, when two saved Snowflake connections to one account shared a session.
- Stop on a Snowflake query cancelling every other query on the same connection, including a sidebar refresh or a save.
- `tablepro://` deep links ignored on iPhone and iPad, from the widget, a Live Activity or a shortcut.
- iOS PostgreSQL and Redshift reading another schema's table of the same name for columns, indexes and foreign keys.
- iOS SQL Server using the login's default schema rather than the one the toolbar showed, Truncate and Drop included.
- Computed SQL Server columns offered as editable and written into the `INSERT`, on both Mac and iOS.
- A CSV export writing a real NULL and the text `NULL` identically.
- A JSON export emitting a leading-zero string such as `01234` as an unquoted number, which no JSON parser accepts.
- A SQL `INSERT` export quoting identifiers for ANSI on every engine, which MySQL and MariaDB reject outright.
- Insert Row on iPhone and iPad writing every column, blocking a `NOT NULL` column with a default. (#2543)
- NULL offered on a `NOT NULL` column in Insert Row and the row editor on iPhone and iPad.
- Insert Row on iPhone and iPad writing a generated column, which every engine refuses.
- Both halves of a composite integer primary key left out of the insert on iPhone and iPad.
- Typed values discarded when Insert Row opened before the column list had loaded on iPhone and iPad.
- Insert Row offered on Redis connections on iPhone and iPad, where it can only fail.
- Missing search field in a connection's Tables tab on iPhone and iPad. (#2544)
- A search from one connection or table still filtering another's list on iPhone and iPad.
- A staged drop or truncate running against the database in front at Save time rather than the one it was staged in.
- Unqualified `DROP TABLE` for every object on Oracle, Dameng, Trino, Snowflake and BigQuery, whatever its kind.
- Dropping a table closing the tab on a same-named table in another schema or database.

### Security

- SQL injection through a Snowflake schema or routine name containing a backslash.
- Safe Mode on iPhone and iPad letting a write run when it followed a comment or a CTE.

## [0.68.1] - 2026-08-26

### Changed

- Query results stop fetching at the row limit on MySQL, PostgreSQL, SQLite, MSSQL, Oracle, Cassandra, Redis, DynamoDB, BigQuery, Snowflake, Trino and ClickHouse. (#2427)
- ClickHouse reads a capped result in one request instead of a separate `LIMIT 0` round trip for the columns.
- Structure editor undo granularity set by the operation instead of run loop timing.

### Fixed

- Row limit ignored for a parenthesised `SELECT`, a `TABLE` statement or a `VALUES` list. (#2427)
- Cancelling an export or a schema compare left the database still sending rows on MySQL, PostgreSQL, MSSQL, Oracle, Cassandra and Trino.
- An aborted PostgreSQL read charged its leftover rows to the next query on that connection.
- Syntax error when sorting a query result whose SQL ends in `LIMIT`.
- The user's own `LIMIT` dropped when sorting replaced an existing `ORDER BY`.
- Fetch All sending the previous run's parameters after a query that had none.
- A SQLite `UPDATE` or `DELETE` alone in a query tab reporting success instead of the rows affected.
- Stall on switching between two loaded table tabs, growing with the rows they hold. (#2424)
- Scroll position lost when switching away from a table tab and back. (#2424)
- A table statistics command on every switch between two table tabs. (#2424)
- Another table's size and row count in Table Info when its statistics arrive late. (#2424)
- Active editor tab barely distinguishable from the inactive ones, worst in light appearance. (#2428)
- No selected editor tab at all in a background window on macOS 14 and 15. (#2428)
- Editor tab strip ignoring Increase Contrast and Reduce Transparency. (#2428)
- Crash when a file changes in a linked SQL folder. (#2432)
- Crash when a file changes in a linked connection folder, and on quit with one configured.
- iOS: crash the first time the system reports memory pressure.

## [0.68.0] - 2026-08-25

### Added

- Compare & Sync between two databases, over schema objects or row data. Starter license. (#721)
- Seat release, team roster, per-Mac last use and macOS version, and your role in Settings > License.
- Copy Key in Settings > License, kept out of clipboard history.
- Support TablePro in the Help menu, the welcome window and the sidebar.
- Triggers as a sidebar section, alongside Procedures and Functions. (#2383)
- Procedures, functions and triggers on MSSQL, Oracle, SQLite, ClickHouse, DuckDB, Snowflake, BigQuery, Cassandra, LibSQL, Cloudflare D1, Teradata and Dameng. (#2383)
- Read-only source viewer for procedures, functions and triggers, with Copy, Export and Open in Editor. (#2383)
- Procedures, functions and triggers in the quick switcher, with argument signatures on ambiguous names.
- Compare, a fourth EXPLAIN plan mode, and pinning a saved plan. (#2380)
- Beancount tables for `directives`, pads, named queries and custom directives. (#2399, #2413, #2415)
- Account booking, note tags and links, and balance assertion details on Beancount tables. (#2415)
- Local table load history, kept 7 days and never uploaded. (#2395)
- `list_triggers` for MCP clients, and `return_type` and `language` on `list_routines`.

### Changed

- Settings > License in place of Settings > Account, with iCloud Sync in its own pane and Linked Folders under General.
- The license pane states an expired, suspended or unverified license inline, with one action and a purchase link.
- Sync Paused, a separate state for a license the app could not check.
- One Refresh in Settings > License, replacing Refresh and Check Status.
- The license key masked and not selectable.
- The PRO badge names the gated feature and links to the pricing page.
- The data grid draws its own cells and column separators, opening a result with hundreds of columns at once. (#2381)
- The inline cell editor scrolls a long line instead of wrapping it. (#2381)
- Row inspector fields, cell popovers and the Compare row diff follow the data grid font. (#2393)
- The connection color as a badge behind the connection name, a dot on the rail icon, and deeper tag badge fills. (#2398)
- A database stays in the connections strip until you close its entry; Close ends the connection on the last one.
- Autocomplete and the database picker follow the query tab's own database and schema.
- Beancount postings keep their own flag, price, and resolved lot date and label.
- Beancount connections report the active `rledger` or Python Beancount version.
- Beancount ledger plugins are skipped unless the connection turns on Run Ledger Plugins.
- Turkish, Vietnamese, Simplified Chinese and Traditional Chinese cover every remaining English string.

### Fixed

- A table with 500 columns pinning a core for 20 seconds and taking a gigabyte to open. (#2381)
- Flickering columns, blank columns and an unpainted gap while scrolling a wide result sideways. (#2381)
- A second of delay opening the inline editor on a result with hundreds of columns. (#2381)
- Find, arrow keys, the inline editor and Size All Columns to Fit unable to reach a column scrolled off the side.
- Return opening no editor on a row selected with the arrow keys, and Tab or Shift+Tab out of a row's end doing nothing.
- An empty grid the first time a table is opened in a window with no tabs. (#2342)
- One table click running its query twice, and a closed tab leaving its query counted as running. (#2342)
- Crash exporting two same-named tables from different schemas to SQL. (#1968)
- SQL export writing rows into another schema's same-named table, and dropping columns and keys after the first. (#1968)
- One of two PostgreSQL function overloads missing from the sidebar, with Show DDL opening an arbitrary one. (#2383)
- MySQL Show DDL reading the session database instead of the one being browsed. (#2383)
- Routine tooltips, VoiceOver labels and Copy with Signature showing a return type in place of the arguments. (#2383)
- Duplicate routine rows in the flat sidebar taking the selection back to the first of them. (#2383)
- MySQL triggers losing their definer, `WHEN` clause and ordering, and Oracle triggers showing a header with no body.
- The welcome window offering Activate License to a Mac that already holds one and has just been offline.
- iCloud Sync calling an unverified license missing, and reporting a live sync after the license was removed.
- The app freezing after turning on iCloud Sync with many saved column layouts.
- Every settings write failing once the sync record cache filled the preferences file past the 4 MB limit.
- The sync status returning to Synced when sync was turned off mid-sync.
- The license server never contacted again after removing and re-adding a license in one session.
- The device list error surviving a later successful refresh, and a renewal warning counting zero days above Expired.
- A previous team's shared connections and saved queries surviving deactivation.
- The connections strip disappearing when you click the entry you came from.
- Cancelling a close leaving the window on the connection the strip revealed.
- A strip entry in another window raising that window without showing the connection.
- A disconnected connection's entries dropping to the bottom of the strip, and all but one leaving it.
- A connection opened from a file or a URL losing its strip entries when its session ends.
- The connections strip's saved arrangement growing without bound.
- Bulk tab close saving the tab on screen, and asking about another database's unsaved work.
- A connection's color and name not reaching the toolbar and workspace rail until the next reconnect. (#2398)
- An invisible connection dot in the history drawer and compare strip, and a warning icon in the engine color. (#2398)
- The JSON viewer keeping its old font after a font, theme or text-size change, and hex dumps wrapping mid-line. (#2393)
- AI inline suggestions written without the schema, and columns missing for a table named with a capital letter.
- Case-insensitive filters and completion on Redshift falling back to PostgreSQL's ASCII-only ILIKE.
- PGlite connection form offering SSH, SSL, Cloudflare Tunnel and SOCKS panes, and a password field.
- Redshift and CockroachDB system databases listed in the sidebar as ordinary user databases.

## [0.67.1] - 2026-08-22

### Added

- Environment tags for database favorites, with sidebar filtering, direct open, and iCloud sync. (#1553)
- Open in Window for row inspector text fields.

### Fixed

- Background tab eviction dropping query, pinned, edited, and in-flight results.
- Result display cache exceeding its memory budget when a cached row's values grew.
- Data grid reformatting every cell while scrolling after undo, redo, a theme change, or a display-format change.
- Autocomplete bulk-loading every column of a schema too large to cache.
- Empty grid on a background tab whose column metadata arrived after its rows were freed.
- Saved connections failing to load when their SSH settings predated the agent socket field.
- Switch Connection and Open Database doing nothing on a narrow window or without their toolbar button.
- Large text values clipped in the row inspector, and unselectable when the row is read-only.
- Large `VARCHAR(MAX)`, `NCLOB`, and `Nullable(String)` values stuck on one line in the inspector.
- Empty context menu when right-clicking a read-only inspector field.
- Editor crashes reading text a newer edit had removed. (#2338, #2339, #2340)
- Search highlights and diagnostic underlines moving when their text was deleted. (#2341)
- Toolbar stuck on "Executing…" after a query ended, and session context buttons emptying mid-query. (#2342)
- SQLite queries showing an empty table instead of reporting a lock or volume error. (#2355)
- Stop not ending a SQLite query waiting on a database locked by another program. (#2363)
- Broken documentation links in the XLSX, MQL, and SQL Import plugins.

## [0.67.0] - 2026-08-21

### Added

- MongoDB filters on nested and array-element fields, with any-element and same-element matching and type-aware values. (#2315)
- Back and Forward through a tab's browse history, on `Ctrl+Cmd+[` and `Ctrl+Cmd+]`. (#2316)
- Drag to reorder editor tabs, with Move Tab Left and Move Tab Right on the tab's menu.
- Result tabs named after the statement that produced them; picking one moves the editor cursor to it. (#2280)
- Statement navigation on `Ctrl+Cmd+Left`, `Ctrl+Cmd+Right`, `Ctrl+Cmd+Enter`, `Option+Shift+Up` and `Option+Shift+Down`. (#2279)
- Swipe left on a saved connection in the welcome window for Edit and Delete. (#2310)
- Current-statement highlight and a per-statement run button in the editor gutter. (#2278)
- Notifications when a long-running query, import, export, backup or save finishes in the background. (#2265)
- Code folding in the SQL editor, the DDL and trigger views, the import preview, the AI review sheet, chat code blocks and the JSON viewer.
- `Cmd+F` find bar over table results, with Search All Rows for a server-side match.
- Native bar, line, area and scatter charts over query results. Starter feature.
- Redis Sentinel and Redis Cluster connection modes. (#1021)
- DuckDB connections can open a Parquet, CSV, TSV, JSON or NDJSON file read-only.
- Korean localization for macOS, iPhone and iPad. (#2219, #2264)
- Help > Acknowledgements, listing the 38 bundled open source libraries with their licenses.
- Plugins signed by a third-party Apple Developer ID install after you trust the developer by name.
- Local hash-chained execution log of every authorized database operation, with statements stored as digests.
- A minimum Safe Mode level enforceable through a macOS configuration profile.
- Execute All Statements in the Execute button's menu. (#2230)
- Double-click or `Return` on a table keeps its tab instead of reusing the preview tab. (#2235)
- View > Result View switches the results pane between Data, Structure, JSON and Chart.
- MCP: the 2026-07-28 protocol revision, with the two previous revisions still supported.
- MCP: server discovery in one call, naming protocol versions and capabilities.
- MCP: cache lifetimes on tool, prompt and resource listings.
- MCP: 27 new tools, covering schema metadata, query plans, row counts and statistics, users and grants, sessions, paginated browsing, inserts, transactions and DDL.
- MCP: prompt templates built from the live schema, for explaining a schema, writing SQL, reviewing a query, proposing indexes, writing a migration, auditing data quality and summarizing a period.
- MCP: argument completion from a connection's real tables, databases, schemas and columns.
- MCP: change notifications over a single long-lived stream.
- MCP: destructive statements can be confirmed in the client.
- MCP: progress updates from a long-running tool call reach the client.

### Changed

- The results status bar was rebuilt: one fixed height, the row count on the left, controls that keep their place while a table loads, and Add Row moved to the toolbar.
- Row counts and number grouping read correctly in every language.
- The row count reflects what the grid is showing, and stays on screen for an empty result.
- The rows-per-page menu accepts a locale-formatted number and states the range it takes.
- An estimated row total is marked as an estimate, and Last and All rows wait for Count Exactly.
- `Cmd+F` on a table tab opens the find bar; the filter panel keeps `Cmd+Option+F`.
- Find Next and Find Previous work on the data grid.
- The JSON and PHP tree filters ignore accents, so `cafe` finds `café`. (#2204)
- Picking a database in the connections strip returns you to the tab you last used in it. (#2217)
- Tabs showing same-named objects from different databases carry the database in their name. (#2217)
- Save in the unsaved-changes prompt closes what you asked to close once the save lands.
- A column value filter survives switching result mode and switching tabs. (#2251)
- The connection form's Browse button offers only the file kinds the driver opens.
- The iOS Shortcuts documentation states which app build each action needs.
- TablePro is built in the Swift 6 language mode, across the app, both mobile apps, all 31 plugins and the shared packages.

### Removed

- MCP remote access. The server binds to this Mac only.

### Fixed

- Forward slashes inside a nested object or array value are no longer escaped as `\/` in the JSON view and the right sidebar. (#2322)
- A MongoDB filter TablePro cannot translate matches nothing instead of the whole collection. (#2315)
- The raw filter row works on MongoDB, and reads Raw Filter on databases that do not speak SQL. (#2315)
- Match Case applies to text fields only, so turning it off no longer breaks a MongoDB number, date or ObjectId filter. (#2315)
- Preview Referenced Row from the Query menu reads the cell you focused instead of counting columns from the left.
- Preview Referenced Row works on SQL Server, and on iPhone and iPad on SQL Server and Oracle.
- Open Quickly no longer draws a rectangular outline around its Liquid Glass surface on macOS 26 and later. (#2321)
- Skip and Continue keeps going after an unreadable line in a JSON import.
- An import no longer counts rows it dropped because they matched no mapped column.
- Retrying an import of a compressed `.sql` file no longer leaves the expanded copy behind.
- Importing into a new table can be retried, reusing and clearing the table the failed attempt created.
- The SQL import dialog no longer offers CSV and JSON in its format picker.
- Import and export result alerts stay on screen instead of closing with the progress sheet. (#2314)
- A failed import reports its line number, statement and server message instead of only the rollback error. (#2314)
- The failed statement list is copyable again, with Copy Details on both alerts.
- TablePro stays out of the Dock and the app switcher when an MCP client starts it.
- A confirmation TablePro cannot attach to a window comes to the front instead of waiting behind other apps.
- Settings > Integrations reports a running MCP server even when Enable MCP Server is off.
- Deleting a connection with saved queries always warns that they go with it. (#2310)
- Deleting a connection you published to the Team Library no longer deletes your local copy instead.
- Connections in a linked folder or the Team Library open on double-click and on `Return`.
- A connection whose deletion could not be saved no longer vanishes until the next launch.
- Select All, `Ctrl+J` and `Ctrl+K` no longer skip favorited connections outside a group.
- A column whose cells carry an action button no longer cuts its value short, and late-arriving enum, set and foreign key metadata widens it. (#2303)
- Size to Fit and double-clicking a column edge measure the loaded page instead of about 30 rows of it. (#2303)
- 235 Turkish strings that were marked as translated but still held English now read in Turkish.
- A transaction that failed on commit says so instead of blaming the last statement that worked. (#2280)
- Opening an Oracle connection for the first time no longer leaves the object list spinning forever. (#2294)
- An object list that cannot load says so and offers Retry instead of retrying silently every 15 seconds. (#2294)
- A metadata connection whose startup commands stall gives up after a minute and reports it.
- Oracle reports a connection that dropped during setup as failed, and closes a connection it gave up on. Needs the updated Oracle plugin.
- iOS: a DuckDB contains filter matches case-insensitively, and offers the case sensitivity control.
- Deleting a connection removes its saved queries and their folders from iCloud too.
- A database type is drawn in the colour its own plugin declares everywhere, instead of two tables that disagreed on 12 of 23 types.
- Save on the unsaved-changes prompt applies staged structure edits from any view, and leaves the tab open when the save is refused, cancelled or rejected.
- Opening one table in two tabs gives each tab its own structure editor, sub-tab, filter and sort.
- Clicking another table in the object browser no longer silently discards staged structure edits.
- Switching between two structure or Create Table tabs no longer leaves the incoming tab's buttons dead.
- Twelve commands spell their trailing ellipsis the way macOS does, in the menu bar and the context menu alike.
- A `BEGIN ... END` body runs whole from the editor instead of being split at every semicolon inside it. (#2278)
- A semicolon inside a MySQL `#` comment is no longer read as a statement boundary. (#2278)
- A failed refresh no longer empties the stored procedure and function lists.
- Switching to a PostgreSQL database you cannot open reports the failure and leaves the connection where it was.
- Plugins from the registry are notarized, so Gatekeeper stops blocking them. Every plugin needs to be published again to pick this up.
- Installing a plugin from a ZIP clears the quarantine flag from the whole bundle, not only its top level.
- DuckDB lists its databases, schemas, tables and columns on a Mac that cannot reach the internet. (#2285)
- A DuckDB UUID, ENUM, list, struct, map or time zone aware timestamp column no longer crashes TablePro.
- A DuckDB view opens as `CREATE OR REPLACE VIEW` instead of two statements spliced together.
- Switching DuckDB database by a name differing only in capitalisation lists that database's objects.
- A DuckDB connection that fails after opening the file releases it instead of locking it until quit.
- A DuckDB connection that opens a file but reports no catalog fails with that reason.
- A mistyped Parquet or CSV path says the file is missing instead of creating an empty database.
- A new DuckDB connection can be saved; the form no longer requires a database name it offered no field for.
- Opening a table on Dameng, Oracle, BigQuery, Elasticsearch and etcd no longer puts up a Switch Failed alert. (#2262)
- Switching schema on Dameng, Oracle, BigQuery, Snowflake and Trino re-reads only the routines instead of the whole object list. (#2262)
- Open Quickly lists each schema once on Dameng, Oracle and BigQuery.
- The Settings window is titled after the pane you are on, and refuses to be resized smaller than a pane can draw.
- Redis Sentinel and Cluster connections show their nodes in the connection list instead of the word Redis alone.
- Redis Cluster routes `OBJECT`, `MEMORY`, `SORT`, `GEORADIUS`, `ZUNIONSTORE` and `ZINTERSTORE` to the right shard on Redis 6, where the fallback routing table disagreed with the server on 32 counts.
- Redis reports what the server actually answered instead of clearing a refused write from the grid.
- `SET key value KEEPTTL` keeps the expiry, and SET options TablePro does not model are sent to the server untouched.
- A Redis command whose reply timed out is re-sent only when it provably never reached the server.
- A Redis `SCAN` that returns an error reports it instead of showing an empty keyspace.
- Floating point values show the shortest digits that identify the stored number exactly, on MongoDB, Elasticsearch, ClickHouse, Snowflake, DynamoDB, Beancount and JSON import.
- A 32-bit float bound as a query parameter keeps its own precision, and a value that is not a real number binds as null.
- Editing a MongoDB row keeps each field's stored type, decimals and 64-bit integers included, at any nesting depth.
- MQL export writes very large and very small numbers as numbers instead of quoted strings.
- A nested value too long to show in full is no longer written back or exported as a fragment.
- Dameng results are complete instead of stopping at the server's first 32KB batch. (#2262)
- Dameng tables with a `CLOB` or `BLOB` column read the right columns, rows and values. (#2262)
- Creating a Dameng table works when it has an index or a column comment, and so does changing a column's name and type at once. (#2262)
- Column comments show up on Dameng tables in a schema not named after its owner. (#2262)
- Dameng connections recover after a query is stopped instead of failing every statement for up to 30 seconds. (#2262)
- Query Insights keeps each aggregate's query text and error inside the selected connection, source and date range. (#2268)
- A plugin's own connection fields reach the connection form, so Redis gets its Key Separator field and its ElastiCache IAM section. (#1021)
- A connection that lists its servers in a host list works over an SSH tunnel, MongoDB replica sets included.
- A rows-per-page value large enough to overflow no longer crashes TablePro.
- Changing rows-per-page on any page but the first no longer strands you on a mislabelled page.
- Rows past a driver's row-count estimate are reachable.
- All rows loads all of them instead of the estimated number.
- Turning a page while Count Exactly is running no longer leaves a spinner that never stops.
- A page number typed for one tab is no longer applied to another.
- A table shows the range it actually loaded rather than its estimate.
- A fresh query tab no longer shows a sliver of a status bar that jumps to full height on the first run.
- VoiceOver reads the applied filter count on the Filters button and skips the status bar's separator dots.
- JSON result mode shows the rows the grid is showing, in the same order, and resolves a selection to that same row. (#2251)
- Rows marked for deletion no longer appear in JSON result mode, and the count line says how many are held back. (#2251)
- Editing a cell in a result you clicked back to writes to that result's own table.
- A result whose table TablePro cannot identify no longer looks editable.
- Running several statements no longer carries the previous run's primary key over to the new table.
- Column details that arrive after a query land on the result that asked for them.
- Editing a field in the row inspector obeys the same rules as the grid.
- Rows loaded by Fetch All stay with the result they were loaded for.
- Switching between results asks before discarding unsaved edits.
- Every restored tab hides the columns you hid for its table, not just the tab that was in front.
- A query tab reopens with the caret where you left it, on every tab rather than the front one.
- Restored tabs keep their sort and page number, not just the tab that was in front.
- A restored tab reopens on the rows it was showing, because the page number is saved with its page size.
- Scrolling a result with hundreds of columns is no longer slow; only the columns near the viewport are built. (#1219)
- A column you hid keeps its place in the column order.
- A row you are inserting shows empty values in JSON mode instead of TablePro's internal marker.
- `Cmd+F` no longer opens a find bar in JSON result mode, where it could never match. (#2244)
- The Filters button and `Cmd+Option+F` open the filter panel in JSON result mode. (#2244)
- Add Row, Duplicate Row, Paste and Delete no longer collapse the JSON view to the row they touched. (#2244)
- The date picker on an empty date or timestamp cell starts at your own clock and writes your own time. (#2241)
- A time value carrying a UTC offset follows your chosen date format instead of showing as raw text. (#2241)
- Open in New Tab opens a second tab for a table that is already open. (#2235)
- Following a foreign key into a new tab no longer overwrites the filters on a tab already showing that table.
- Opening a table from the sidebar while the object list is still loading opens it.
- Opening a table from Favorites gives it a tab of its own.
- A Cloud SQL Auth Proxy or Cloudflare tunnel that fails to start reports the last thing it said.
- The Cloud SQL Auth Proxy and the Copilot language server are checked against their pinned version and digest on every start, and reinstalled when either no longer matches.
- Editing a connection keeps its favorite mark, its place in the list, and its always-allowed AI tools.
- MongoDB, Cassandra and Trino connections can name a database, keyspace or catalog in the connection form. (#2234)
- Sorting a column keeps working after you hide or show columns. (#2234)
- Hide All hides every column of a MongoDB collection, fields that appear only in later documents included. (#2234)
- Opening a `.sql` file that is already open shows its tab instead of replacing what you typed in it.
- A `.sql` tab reopened from Recently Closed knows it has unsaved edits.
- Table maintenance from the object browser runs against the database the table you picked lives in.
- A table that exists in two databases can be opened in both. (#2217)
- Server Dashboard, Users & Roles, Query Insights, ER Diagram and a linked SQL file select the tab they already opened. (#2217)
- The empty Favorites sidebar fits its width on macOS 15 instead of running past both edges.
- Table favorites and saved queries sync through iCloud; their record types had never been created in the schema.
- An SSH profile that uses a jump host syncs.
- A connection carries its favorite mark, every tag, and its AI rules and always-allowed tools to your other Macs.
- iOS: a connection's query timeout syncs instead of being dropped on upload.
- The inspector button stays at the right end of the toolbar when the inspector is open.
- The Tables and Favorites switch keeps following the sidebar after you open Customize Toolbar.
- Refresh, New Tab, Open Quickly, Export, Database, Results and Dashboard are dimmed in the toolbar's overflow menu when they cannot run.
- iOS: a value containing a backslash, a newline or a carriage return is stored as you typed it on PostgreSQL, Redshift, SQL Server, SQLite, DuckDB and Oracle.
- iOS: PostgreSQL sessions set `standard_conforming_strings` on.
- iOS: Add Row to Table and Add Rows to Table write to the database or schema you picked in Shortcuts.
- iOS: all three Shortcuts actions are found by searching TablePro, and are grouped under Database.
- `Cmd+W` closes the Settings and Integrations windows, the JSON and PHP viewers, the connection form and the column inspector.
- The File menu names the close command after what it will close.
- A JSON or PHP tree filter reveals nested matches, searches the whole of a long value, keeps rows expanded, and says when it finds nothing. (#2204)
- Copy Value on a JSON object or array copies that part of the document instead of a summary. (#2204)
- Closing a tab holding unsaved cell edits, `.sql` changes, staged structure changes or staged user and role changes asks before discarding them.
- A tab with unsaved cell edits shows the unsaved dot.
- Closing a tab no longer leaves its unsaved cell edits loaded behind it.
- A `.sql` file opened from a linked favorite can be opened again after its tab is closed.
- Staged structure changes and a table definition in progress survive switching tabs, and switching a table tab between Data and Structure.
- Timestamps written with a space before the offset, or with fractional seconds, follow your chosen date format.
- Switching connection no longer empties the SQL editor or kills its undo, highlighting, shortcuts and Vim mode. (#2236)

### Security

- A read-only MCP token can no longer run a statement that writes; an unrecognized statement is treated as a write, and statements that reach the filesystem or run a program are refused.
- Safe Mode confirms MCP writes instead of pre-clearing them.
- A token limited to some connections no longer sees the names, hosts, ports and usernames of the others.
- With authentication off, a local caller is read-only and cannot administer anything.
- The activity log records the calling token, stores statements as digests, is hash chained, and is no longer readable by other accounts on the Mac.
- Repeated bad tokens are rate limited, requests with no credentials included.
- A pairing link is verified and its destination shown before you approve it, a failed exchange burns its code, and approving no longer revokes an unrelated token of the same name.
- A malformed cancellation message no longer crashes the app.
- An MCP session identifier is no longer usable as a credential.
- Secrets belonging to separately distributed drivers are stored in the Keychain and stripped from exported connections. Existing values move to the Keychain on the next save.

## [0.66.0] - 2026-08-19

### Added

- Tree sidebar layouts group each database or schema's tables, views, materialized views, foreign tables, procedures and functions into collapsible folders. (#1590)
- Dameng DM8 connections through a downloadable plugin, with schema browsing, table editing, metadata, DDL, transactions, EXPLAIN, query cancellation and a query timeout. Stopping a query closes its connection, and TablePro reconnects on the next one. (#1671, #2003, #2010)
- SQL Server connections can sign in with Microsoft Entra ID on Azure SQL Database, Azure SQL Managed Instance and SQL Server 2022. Sign-in runs in your browser and honours multifactor authentication and Conditional Access. Set it up on the Mac; iPhone and iPad prompt to sign in once the connection syncs over.
- Query Insights, a Starter feature in **Database > Query Insights**, summarizes the query history on your Mac: which queries you run most, which are slowest, which got slower and which fail. Queries that differ only by their values count as one, and nothing leaves the Mac. (#2107)

### Changed

- Five on-screen strings dropped their em dash, including the JSON and PHP viewer titles and the expired-license banner in **Settings > Account**. The JSON viewer title can be translated now.
- The Quick Switcher is now **Open Quickly**, in the **File** menu under Open File. `Cmd+Shift+O` is unchanged and still rebindable in **Settings > Keyboard**. (#2185)
- `Cmd+Return` opens the selected item in a new tab in Open Quickly, alongside `Option+Return`. (#2185)
- Open Quickly is drawn on the system Liquid Glass material on macOS 26 and later, and keeps the blurred popover material on macOS 14 and 15.
- Open Quickly's scope filters are a segmented control inside the panel now, instead of buttons that vanished as soon as anything was listed, which left four of the five scopes unpickable with the mouse.
- Open Quickly has a footer for `Return`, `Cmd+Return`, `Cmd+1` to `Cmd+5` and `Escape`. The `Escape` hint reads **Clear** while the field has text and **Close** when it is empty.
- A connection that fails because a Microsoft Entra ID or AWS SSO sign-in expired now offers to sign in again and reconnects for you, both when you open it and from the connection form's Test button.
- The editor tab bar moved into the window chrome below the toolbar and lines up with the content pane, with its tabs in a filled track and the selected tab raised out of it. It still appears only once a connection has a second tab.
- Tree layout opens a connection with its current database and schema expanded, unless the connection already remembers what you left open.
- DuckDB connections now report a database name, so their saved column widths, per-table filters, favorites and recent tables reset once.
- Turkish, Vietnamese, Simplified Chinese and Traditional Chinese cover 298 strings that were still showing in English, including the Query Insights tab, the Window and Help menus, the query plan viewer, the connection progress steps and the Microsoft Entra ID sign-in prompts.

### Fixed

- Right-clicking a database and choosing Export now exports from the database you picked, with everything in it selected, instead of listing another database's tables. On DuckDB and PGlite, where a second connection cannot reach another database, Export is offered only for the active one.
- On Oracle, Dameng and BigQuery, "Close Tabs for Other Databases" closed every query tab; it now closes only tabs in a different schema. The menu item reads "Close Tabs for Other Schemas" there, and Open Database reads "Open Schema".
- A `tablepro://` link applies the database first and the schema second, instead of applying a database name as a schema on connections that have schemas, and ignores a segment the connection has no place for.
- On connections with schemas, the toolbar shows the database and the schema side by side, each opening its own list, and the schema picker is back at the foot of the object list. Clicking the schema name used to open the database list. (#2196)
- Data-grid columns reserve space for their trailing editor and foreign-key actions, so the foreign-key arrow and the enum dropdown chevron no longer widen a column after the rows are drawn, and a value that would otherwise fit is no longer truncated. A column you resized keeps the width you gave it.
- Open Quickly reuses the object list it already built instead of re-querying the database and schema lists and 200 rows of query history each time it opens, which over an SSH tunnel is the whole time the panel sits empty. It rebuilds when the database, schema, database filter, saved queries or query history change, and on disconnect.
- The column value filter, date and time picker, array editor, type picker, binary viewer and sidebar database filter now open against the control they belong to, instead of above and to the left of it.
- The array, JSON, hex, date and type editors and the column value filter close when the rows change, so an editor left open while sorting, refreshing or filtering can no longer save onto a different row.
- Open Quickly's Recent section now includes materialized views, foreign tables, system tables, partitioned tables and external tables, ranks them higher the more you open them, and tells apart two objects with the same name in different schemas.
- Opening a table from Open Quickly reuses the tab that is already open, instead of showing the Open badge and Switch to Tab for a same-named table in another schema and then opening a second tab.
- Open Quickly says it is loading instead of "No results", both while the object list is being fetched and while a search is being ranked.
- Open Quickly's `Cmd+Return`, `Cmd+1` to `Cmd+5`, `Ctrl+J`, `Ctrl+K`, `Ctrl+N` and `Ctrl+P` work with Caps Lock on, and the numeric keypad's Enter works with `Cmd`.
- Toolbar buttons show the shortcut you bound in **Settings > Keyboard** in their tooltip and overflow menu, and the Database and Preview buttons keep their shortcut hint after you switch connection. (#2185)
- JSON results, Copy as JSON and JSON export no longer crash on unsigned or wider-than-64-bit integers, and keep every digit of large integers and high-precision decimals. A value a numeric column cannot represent, such as `Infinity` or digits outside 0-9, is quoted as a string instead of being written as invalid JSON.
- Pasting a large block of text into the query editor no longer crashes the app, and the pasted text keeps its syntax highlighting instead of staying plain for the rest of the session. (#2158, #2172)
- The flat sidebar keeps its Materialized Views, Foreign Tables, Procedures and Functions sections while a connection reconnects after a dropped SSH or proxy tunnel, and the flat and tree layouts show the same object kinds. (#2173)
- `Cmd+C` in the query editor with nothing selected copies the current line instead of emptying the clipboard, and paste accepts RTF and file-path clipboards, fills a grid cell with a single copied value instead of adding a row, and works with focus in the sidebar. (#2172)
- Sixteen-byte SQL binary columns respect their Display As setting in the grid, the row inspector, VoiceOver and single-cell copy, and keep it across a refresh. MongoDB binary UUIDs stay under the driver's Legacy UUID Encoding setting. (#2157)
- A very long single line no longer stalls the app or eats memory, in the JSON value viewer, chat code blocks and the SQL review sheet, and in the SQL editor with Word Wrap on.
- The data grid picks up a theme or appearance change made while it is on screen: an open cell editor repaints, deleted and newly added rows take the new tint in the results and structure grids, and the foreign-key arrow and dropdown chevron follow the window instead of keeping the colour that drew them first. The arrow has no circle now, and the chevron is drawn at its own size.
- Format Query no longer crashes on an unclosed string literal ending in a backslash, as in `select * from t where c like 'C:\`, and leaves an unclosed `/*` comment alone.
- Clicking the right edge of the SQL editor, a strip as wide as 140 points, puts the caret on that line, and text selection works there in the trigger editor, the JSON view, the structure DDL, the SQL review sheet, the import preview and chat code blocks. (#2156)
- Query results are editable again when the `SELECT` aliases its table, as in `select * from users u where u.id = 1`, and when the query spans several lines, starts with a comment, or ends in `FOR UPDATE`. (#2150)
- `UNION`, `EXCEPT` and `INTERSECT` results are read-only now instead of writing an edit into one branch, as are results from a join, a subquery, a CTE, a `FOR SYSTEM_TIME` read, and `FROM ONLY`.
- Results stay editable when you write the schema in front of the table, as in `select * from public.users u`, as long as it is the schema the connection is browsing; naming a different schema stays read-only.
- The connection window no longer draws a rule under its toolbar, which divided two areas of the same colour.
- Empty Structure tabs and structured-value errors keep their toolbar at the top and center the message in the content area below it.
- The sidebar star updates as soon as you add or remove a favorite table, instead of waiting for the sidebar to reopen.
- Save Changes and Preview update as soon as data-grid changes are added, undone, saved or discarded.
- Content stays readable on the blue selection fill in the connection switcher, the database switcher and the query history drawer: the row highlighted when they first open, the failure marker and connection dot, and the connection colour and status marks. (#2140)
- Refreshing the database switcher keeps the list on screen instead of showing a spinner, and a failed refresh no longer hides the databases you were already looking at.
- The database switcher keeps your highlighted database when its details finish loading, and no longer highlights a database the search filter hides, which left Return doing nothing.
- Right-clicking a day heading in the query history drawer no longer clears the selected entry, and right-clicking a row in the connection switcher shows its menu instead of only moving the highlight.
- The query history drawer stops re-reading history once you close it, and a drawer that starts closed does not load until you open it.
- Query History's "Load in Editor" and "Run in New Tab" work again, from the buttons, the right-click menu, and `Return` or a double-click on a row.
- "Run in New Tab" runs the query it opens, and asks first when that query writes, even with safe mode set to Silent.
- A history entry opens in the window of the connection it was recorded against, in a tab bound to its own database, instead of loading into whatever is in front of you.
- DuckDB `TIMESTAMP_S`, `TIMESTAMP_MS` and `TIMESTAMP_NS` columns show their stored value with sub-second digits, not `1970-01-01 00:00:00` on every row. (#2130)
- DuckDB `UUID`, `ENUM`, `BIT`, `LIST`, `STRUCT`, `MAP`, `ARRAY` and `UNION` columns show their value instead of an empty cell. (#2130)
- Querying two DuckDB tables that share a column name no longer repeats one table's value in both columns. (#2130)
- DuckDB tables outside the `main` schema are visible again, with every schema listed in the sidebar and `ATTACH`ed databases shown alongside the one you opened. (#2131)
- An `ATTACH`ed DuckDB file's tables stay out of the database you opened when the two share a schema name.
- A DuckDB table in the default schema is titled `orders` again rather than `main.orders`, and exports preselect the schema you are browsing.
- **File > Save As...** on a table, structure or diagram tab, and **File > Export > Export Results...** with no rows to export, are dimmed now instead of doing nothing when chosen.
- Clearing query history from the drawer says what it will actually delete, instead of promising the connection's whole history when the source filter spares table browsing, row edits, imports and AI queries.
- When TablePro cannot open the query history store, the drawer says so and that your history is still on disk, instead of showing "No Query History".
- A license the server reports as suspended, expired or no longer activated on this Mac pauses Pro features at that check, instead of running on for up to a month because the reply was treated as if the server could not be reached. **Check Status** in **Settings > Account** says what the server replied.
- A license bought with an email address containing a slash can be activated now, instead of telling you to update the app.

### Removed

- **Settings > Data** no longer lists saved table layouts and filters. TablePro still remembers both; reset columns from the table's Columns popover and filters from the filter panel.

### Security

- Paid features are read from the signed license, so an edited or copied local copy cannot enable them. TablePro honours a machine binding when the server sends one. (#2181)

## [0.65.0] - 2026-08-16

### Added

- Query History is a resizable drawer that opens per connection and remembers its height, its filters and whether it was open. Entries group by day and load in pages, so history older than the most recent few hundred queries is reachable for the first time.
- Query History filters by where a query came from: the editor, EXPLAIN runs, the SELECTs the app generates while you browse a table, grid row edits, structure changes, imports, and AI or MCP clients. It shows your own queries by default.
- Query History filters to failed queries only, and by last hour, today, last 7 days or last 4 weeks. It can be scoped to one connection or searched across all of them, and names the connection each query belongs to when you widen the scope.
- Query History works from the keyboard. Arrow keys move through entries, and `Return` or a double-click loads one into the editor.
- Query History has a pause button. While it is paused nothing is recorded from any source, including row edits, structure changes, imports and AI clients. Pausing stays on the Mac you press it on.
- Clearing query history from the drawer clears only what the drawer is showing, so clearing one connection leaves the others alone. Settings still clears everything.
- A query plan opens as a result tab next to your query results, so you can switch back to the data without re-running the query, and a plan can be pinned.
- MySQL `EXPLAIN FORMAT=TREE` and `EXPLAIN ANALYZE`, plus PGlite, Cloudflare D1, libSQL and Turso plans, render as a diagram and tree instead of raw text.
- Plan diagrams zoom with a trackpad pinch, a two-finger double tap, or Cmd and scroll, fit to the window, and copy or export as a PNG.
- The plan tree has resizable, sortable Operation, Cost, Rows and Actual Time columns, arrow-key navigation, a right-click menu to copy a step, and a detail panel you can resize.
- Plan steps show a cost badge whose shape and colour escalate together, so cost reads without relying on colour.
- The ER diagram uses the same zoom and scrolling as the plan diagram, gaining two-finger double tap, Cmd and scroll, and standard scrollers.
- PostgreSQL array columns of a simple type, including arrays of an enum, get a list editor in the data grid: one row per element, with reordering, add, remove and NULL per element. An empty array and a NULL column stay separate values. Arrays of `jsonb`, `bytea` or composite types, and multi-dimensional values, keep the plain text editor.
- The editor underlines a structural mistake as you type, such as a closing bracket with no opener or an unterminated comment. On MongoDB it also reports what the query parser rejects. A half-written statement is never flagged. (#2095)
- PostgreSQL enum values are suggested when you compare against an enum column, so `WHERE status = ` offers the labels the type declares. (#2095)
- PostgreSQL autocomplete knows the operators, including `::`, the JSON ones, array and range containment, regex matching and full-text search, about 400 built-in functions, and multi-word syntax such as `ON CONFLICT DO UPDATE SET` and window frame clauses. (#2095)
- Autocomplete for MongoDB queries. `db.` lists collections, `db.users.` lists the driver methods, and inside a query you get field names, nested paths such as `address.city`, and the operators valid in that spot. (#2095)
- MongoDB updates accept an options argument, so `db.users.updateOne({...}, {...}, {upsert: true})` upserts. `arrayFilters` and `hint` are passed through too. (#2095)
- The MongoDB editor accepts mongosh value constructors in filters and pipelines, so a value copied from the grid pastes straight into a query. Covers `ObjectId`, `ISODate`, `Date`, the `Number*` family, `Timestamp`, `BinData`, `HexData`, `MinKey`, `MaxKey` and the UUID names. (#2086)
- Format Query follows the editor language. On a MongoDB tab it lays out filters and pipelines by nesting depth instead of running the SQL formatter over them. (#2095)
- Legacy UUID Encoding on a MongoDB connection, so binary UUIDs written by the Java, C# or Python drivers read as UUIDs instead of hex. Filters, edits and MQL exports write the same bytes back. (#2086)
- Select several databases or schemas in the sidebar tree, or in the database switcher, and drop, refresh, copy names or export them at once. Shift-click and Cmd-click extend the selection.
- The sidebar follows Sidebar icon size in System Settings > Appearance, so it matches Finder and Mail. A Row Size control in General settings and in View Options overrides it when you want to fit more objects on screen.
- Right-clicking a row in the object list or the Favorites list highlights the row the menu will act on, the way Finder does. Right-clicking the empty space below either list gives a menu too, which is where View Options, New Query, New Favorite, New Folder and Add Linked SQL Folder now live.
- Add to Favorites is in the sidebar's right-click menu, so it no longer needs a hover to reach.
- Typing a name in the database tree jumps to the matching object.
- Quick Switcher searches tables, views, saved queries and recent queries across every open connection.
- Drop Schema for PostgreSQL, SQL Server and SurrealDB.
- Editor tabs have a right-click menu for closing tabs.
- Redis key rows have a right-click menu for copying a key or namespace prefix.
- Dropping a SQL file on a connection window opens it. (#2104)
- The Settings window can be resized.
- SSL settings on mobile for MySQL, PostgreSQL and Redis: a mode picker plus CA, client certificate and client key. Import a PEM file, paste one, or use a PKCS#12 file. (#2083)
- A Beancount ledger projects the directives it used to leave in the source file: commodities, documents, notes, events and closes, plus transaction and posting metadata, tags and links. Transactions remain visible with these details when they have no postings. Transactions and postings carry the file and line they were read from.
- A Beancount ledger opened through `rledger` lists what validation found in a `diagnostics` table, with the severity, phase, code and source location of each problem. Document diagnostics refresh when a referenced file is created or removed.

### Changed

- Every open connection now lives in one window. Picking a connection in the connections strip switches that window to it instead of raising a second window. Each connection keeps its own view while it waits its turn, so switching away and back leaves the grid scrolled where it was, the editor's cursor and selection where you left them, and a half-filled sheet still filled in.
- Opening a table or query on a connection you already have open adds a tab to that window instead of opening another window. A tab strip appears once a connection holds more than one tab.
- Closing the last tab leaves the connection open on its empty state. Close Tab again closes the connection, and the window once that was the last one open.
- Window tabs follow your "Prefer tabs when opening documents" setting instead of always forcing tabs, and the Window menu carries Move Tab to New Window and Merge All Windows.
- Clicking a table in the sidebar opens it right away. It used to wait out the double-click interval, about half a second, to find out whether a second click was coming. **Open in New Tab** on the table's contextual menu opens a second copy.
- Opening a table from the sidebar leaves the keyboard in the sidebar, so you can keep clicking or arrowing through tables and watch each one load. Click into the grid when you want to work in it.
- The bar at the bottom of the sidebar is gone, and everything it held moved somewhere a window can never hide. New Table and New View are in the Database menu and the sidebar's right-click menu. Switching schema is Database > Schema. The database filter is View > Filter Databases. The refresh spinner joined the other progress in the toolbar.
- A filtered database tree says so, with a banner naming how many of the databases it is showing and a button to show them all.
- Sidebar section titles are real source list headers now: a short grey title with no icon, and the objects under it sitting at the same depth as a database instead of one step in.
- MongoDB shows a standard binary UUID as `UUID("...")` everywhere, including in exports.
- An imported connection link shows the startup SQL and driver options it carries, before you add it.
- Mobile keeps remote connections open when you switch apps.
- Mobile no longer copies database passwords to iCloud Keychain unless you turn on Sync Passwords. Mac already worked this way.

### Fixed

- The Quick Switcher opens what you searched for. Typing a new search kept the row you had highlighted selected whenever it still matched anything, and searching across connections matches the connection path in every row, so almost any row stayed highlighted while the list reordered under it. `Return` then opened something you had stopped searching for.
- A query that fails shows the database's error again and is recorded in query history. A syntax error, or selecting from a table that does not exist, left the results area blank with no message at all, and opening a table that failed to load was silent the same way. The error also opens the results pane if you had it collapsed. (#2120)
- Running a query with parameters, or several statements at once, no longer stops the tab from accepting any later run.
- Query History no longer mixes every connection's queries together with no way to tell them apart. Loading one could put another connection's SQL into the editor in front of you.
- Searching query history matches as you type, and several words match entries that contain them all, wherever they appear. It only matched whole words sitting next to each other, so `user` found nothing until you finished `users`, and `select customers` found nothing at all.
- Query History keeps the older entries you loaded when a query finishes while the drawer is open, and stops refetching once per statement while a large save or import runs.
- Deleting a connection deletes its query history, its drawer filters and its saved queries with it.
- Trimming history to the retention limits refreshes the open drawer instead of leaving deleted entries on screen, including when the limits arrive from another Mac over iCloud.
- Turning off automatic query history cleanup now actually stops it. Entries were still pruned to the limits every hundred queries regardless of the setting.
- Query history highlights each query for the database it actually ran on. Everything except MongoDB was coloured as MySQL.
- The query history duration column is honest. Ten of the places that record a query reported no duration as `0 ms`; they either measure it now or show `–`, and a query faster than a millisecond shows `<1 ms`.
- Query history rows show a SQLite database by file name instead of its full path, which used to fill the row.
- A failed grid save records one history entry per statement, the same as a successful one, instead of joining them all into a single unusable entry.
- Cancelling an import is no longer recorded as a failed import, and an import no longer reports its statement count as a row count.
- The Quick Switcher no longer fills up with the same statement repeated. It shows each distinct query once, most recent first, and a long list of saved queries can no longer push recent queries out of the panel entirely.
- On iPhone and iPad, a query that failed is kept in history and marked, instead of vanishing.
- Corrected two claims about iCloud sync: it does not sync query history, and there is no history sync limit to reduce when storage is full.
- Running EXPLAIN from the toolbar asks for confirmation when Safe Mode requires it. It skipped that check on every database that offers an EXPLAIN variant, even though `EXPLAIN ANALYZE` runs the query.
- The Stop button can cancel a running `EXPLAIN ANALYZE`, and EXPLAIN runs started from the toolbar are recorded in Query History.
- An EXPLAIN that fails reports the error in the usual place instead of showing it where the plan should be, and Clear Query clears the plan instead of leaving a stale one on screen.
- A query plan that cannot be read as a tree says so and shows the raw output instead of leaving an empty pane, and a second EXPLAIN in the same tab redraws the diagram.
- Plan diagrams line every node of the same depth up on one row, so a tall box no longer pushes its children up into itself.
- Plans that report a cost per node but no startup cost, such as MySQL's, show that cost in the diagram and the tree, and nodes in a plan whose root reports no cost are no longer all painted red.
- Closing a connection removes it from the connections strip, ends its session, and closes its tunnel. It stayed listed as connected, could not be clicked, and its database connection stayed open.
- The strip's close command ends the connection: every tab across every database it has open, its session, and every row it holds in the strip. It used to close only the tabs of one database and leave the row you clicked exactly where it was. Disconnect still ends only the session and keeps the row. **File > Close Connection** does the same from the menu bar.
- Closing a window disconnects every connection it was showing, not just one of them.
- **Open in New Window** on a connection in the strip moves it out of the shared window with its tabs, its session and its unsaved work.
- Cmd+W closes the welcome window. The shortcut was bound to Close Tab, which the welcome window has no answer for, so it did nothing there.
- Typing in a new query tab goes into the editor. Cmd+T left the keyboard on the sidebar, so the first characters you typed went to the object list instead.
- An alert opens on the window you were working in. It could attach itself to a floating panel such as the Quick Switcher, which takes the alert with it when it closes.
- Switching connection no longer rebuilds the toolbar. Its items resize to the connection you switched to instead of holding the previous one's width, the Results button tracks the pane you are looking at, and Snowflake's role and warehouse menus reload.
- Customize Toolbar no longer blanks the connection and status controls, and a connection that loses its session no longer puts your toolbar arrangement at risk. The items you had customized could be dropped for good.
- Main window toolbar buttons are real toolbar items, so icon only mode, display mode customization and the overflow menu all work.
- Toolbar tooltips name what the button does and show the current keyboard shortcut again. Import works from the toolbar, and the Results button shows whether the pane is open. (#2104)
- A tag with no colour is readable in the toolbar instead of drawing white on nothing.
- Refreshing a database or schema from the sidebar no longer empties it. The tables and routines came back only when the refresh finished, and a refresh that failed left an error where they had been.
- Hiding a database in the sidebar's database filter takes effect straight away. The tree kept listing every database until some other change happened to rebuild it.
- The sidebar drops a database from the tree as soon as you drop it on the server, instead of listing it until you reconnect.
- Holding an arrow key in the sidebar no longer opens a tab and runs a query for every object it passes. Arrowing through 20 tables fired 20 queries.
- Arrowing to a table in the sidebar opens it right away. The open waited out the key repeat rate from System Settings, which is up to two seconds, even for a single press.
- Cmd-clicking or Shift-arrowing to select several tables no longer opens the table it added. Building a selection for Truncate, Delete or Export ran a query, replaced the tab, and could switch the active database.
- Right-clicking a table that is not part of the current selection acts on that table. It used to act on the selected tables instead, including for Delete.
- The sidebar object list is a native outline in every layout, so the selected row is drawn as the active selection, arrow keys move between objects, and typing jumps to a name. The flat and schema layouts were SwiftUI lists that could not do any of that.
- Routines, procedures, functions, Redis keys and Recent entries can be selected in the sidebar, so arrow keys reach them and type-to-find lands on them. Clicking a Recent entry highlights the row it opened.
- The Favorites tab is a native outline too, so saved queries, folders and linked SQL files take the keyboard and show a real selection. Team Library entries can be selected for the first time; opening one is now a double-click or Return, and its publisher shows beside the name instead of under it.
- Truncate, Copy Name and Delete act on the sidebar selection in tree layout. They read a selection the tree never published, so they did nothing at all.
- Clicking a row in the sidebar puts the keyboard on the list. The click moved the selection but sometimes left the keyboard in the filter field above it, so the row drew grey and the arrow keys went to the field. Switching to the Favorites tab left the keyboard nowhere at all.
- Opening a table from somewhere that asks for the grid, such as Favorites or Show Structure, puts the keyboard in the grid. Only the first such table of a session did.
- Down arrow in the sidebar filter field moves into the object list instead of being swallowed.
- Typing in the sidebar filter no longer restarts its own delay when anything else redraws the sidebar, so the list settles when you stop typing.
- Collapsing a database or a section while the sidebar filter has text no longer throws away the layout you had before searching. The row sprang back open on the next keystroke, and stayed collapsed once the filter was cleared. A collapse is recorded once AppKit has applied it, so the saved state always describes what is on screen.
- The favourite star in the sidebar takes a click anywhere in its button, not only on the star itself. A near miss selected the table and opened it instead.
- Favorites rows follow the sidebar row size like the object list does, and both lists draw their rows at the same height. One inset its rows a point more than the other, so the two tabs did not line up.
- Renaming a favourites folder edits the row itself. The field used to float above the list, so expanding or collapsing anything left it sitting over a different folder, and a new folder could open its rename before its row existed.
- Disabling a linked SQL folder no longer makes it disappear with no way back. It stays in the sidebar, marked disabled. Choosing the same folder from Add Linked SQL Folder re-enables it instead of reporting that it is already linked.
- Sidebar and inspector widths are remembered per window again. They were saved under whichever connection happened to be selected.
- A connection dropping and reconnecting no longer reopens a sidebar you hid, or closes an inspector you opened.
- The sidebar scrollers follow Show scroll bars in General settings instead of always overlaying.
- The Quick Switcher row that Return will open is highlighted from the moment the panel opens, not only after an arrow key, and Option+Return opens the selected table in a new window tab. The shortcut was documented but never fired.
- The highlighted row in the connection switcher and the database switcher is drawn as the active selection while you type and arrow through it, the way Spotlight does.
- Database icons and the current-database checkmark stay visible on a selected row in the database switcher. They were drawn in the accent colour, which vanished against the accent-coloured selection.
- The drop, truncate, delete and external-link confirmations are standard system alerts that default to Cancel, so Return no longer drops a table, and Escape closes them again. Deleting a column or row from the inspector no longer runs on Return or without asking. (#2104)
- Theme, schema and diagram exports report write failures instead of failing silently, and picking a folder that is already linked says so.
- The export dialog no longer asks for a file name twice, and the save panel validates it.
- Import and export results use standard alerts that size to their content, and the import result lists the statement that failed, not just the line number. (#2104)
- Opening Settings, Appearance no longer replaces the theme saved for the light or dark slot, and a dark theme can no longer be assigned to the light slot. A theme that does not match the slot stays listed while it is the one in use.
- Selected sidebar rows, quick switcher results and the database switcher use the system foreground colour, so labels stay readable under any accent colour and with Increase Contrast on. A selected row in the Favorites list reads correctly too; the linked file and folder icons were drawn in blue on the blue selection.
- Tag badges, the Pro badge, the Vim mode indicator and the date cell picker pick a readable label colour instead of always using white. The selected tag filter is readable on light tag colours, and the picked colour swatch keeps its ring whatever accent colour is set. (#2104)
- Cell range selection and the selected column header dim when the window loses focus, matching the rest of the system.
- Tab moves focus out of the data grid when no cell is active, and cell to cell tabbing skips hidden columns.
- The shortcut recorder captures combinations the menu bar already uses, such as Command W, instead of running the menu command.
- Reduce Motion suppresses the remaining animations, and Reduce Transparency makes the Pro feature overlay fully opaque.
- VoiceOver follows the data grid cell cursor and reports the selected cell range. Editor tabs, quick switcher results, mention suggestions, the Settings pickers, connection tags and the chat composer placeholder report themselves properly, the filter suggestion list announces when suggestions appear, and split view diffs mark added, removed and changed lines for VoiceOver and for Differentiate Without Colour.
- Moving the pointer no longer changes the highlighted mention suggestion.
- Dialog buttons are grouped at the trailing edge in six sheets instead of splitting Cancel to the left, and the split column alert grows to fit longer labels in other languages.
- The titlebar breaks at the inspector divider, so the inspector toggle sits over the inspector pane.
- Two Window menu items that could never run are gone.
- Find in the Welcome window runs from the Edit menu and can be rebound in Settings.
- The integration pairing prompt is modal, can be closed from its title bar, and sizes to its content.
- Installing a missing database plugin shows download progress instead of nothing.
- Nested connection groups show their nesting in the group menus again, and the connection group selector is a standard pop up button. (#2104)
- Connection tags can be removed from the chip itself, and the host list add and remove buttons match the rest of the app.
- Colour swatches show press, hover and keyboard focus, and the selection ring follows the accent colour.
- A chained method on a MongoDB aggregation no longer goes missing. `db.orders.aggregate([...]).limit(10)` dropped the limit and returned everything the pipeline matched. Chaining a method that a query does not support now reports an error instead of ignoring it. (#2095)
- MQL export writes a MongoDB `_id` as `ObjectId("...")`, a date as `ISODate("...")`, and a binary value as `BinData(...)` with its real BSON subtype, so running the script inserts the same types and bytes back. It wrote Extended JSON that mongosh reads as a plain object, and stamped every value as subtype 0. A value nested inside a subdocument is still exported as a string. (#2086)
- MongoDB no longer prints a binary field nested inside a document as a UUID when it is not one, or labels a UUID with the wrong byte order. (#2086)
- Deleting a MongoDB document with a binary `_id` deletes that document. It used to match on the other fields and could remove the wrong one.
- MongoDB again authenticates against the database the connection names when browsing another database, so credentials that only exist in one database keep working.
- PostgreSQL enum columns whose type lives in another schema show their values instead of a plain text box.
- Tables you create in an in-memory DuckDB database show up in the sidebar. The object list was reading a second, empty in-memory database, so a refresh always came back with nothing. (#2108)
- Mobile sends the client certificate and key on MySQL and PostgreSQL connections that use mutual TLS, and a connection whose certificate is missing says so instead of connecting without it while still demanding server verification. (#2083)
- Editing a connection on mobile no longer wipes its SSL settings and per-database options, which then synced the loss back to the Mac. (#2083)
- Redis and Valkey ACL users can sign in on mobile. The username was dropped, so every login was rejected. A rejected login now says what to change, and mobile opens the Redis database index saved on a connection instead of always database 0.
- Mobile no longer gets killed by iOS when you leave the app with a DuckDB file open.

### Security

- SQL Server Verify CA and Verify Identity check the certificate for real on Mac. Both used to encrypt without checking anything, while the picker said otherwise.
- ClickHouse Verify CA reads a PEM certificate authority file, and refuses to connect when the file cannot be read. It used to fall back to the public root store without saying so.
- Mobile checks the SSH server's host key before sending any credential, and asks you the first time it sees a server. It never checked at all, so anyone intercepting the connection received the SSH password.
- A changed SSH host key is reported as changed even when the server offers a different key type. Presenting a new key type used to get the milder first-use prompt.
- Trusting an unknown SSH host key takes a click. Return picks Cancel.
- libssh2 is patched against CVE-2026-55199, where a malicious SSH server could pin a CPU core before authentication.
- A connection's password source no longer runs if the connections file was edited outside TablePro. Save the connection again from the app to confirm the change.
- An import link can no longer make TablePro fetch an AWS credential and send it to the link author's server, or preset the fields that decide where a connection looks for its password.
- Connections pulled from a team library no longer carry startup SQL or credential-resolution options.
- MySQL and MariaDB connections refuse a server's request to read a local file.
- A plugin's signature is rechecked immediately before it is loaded, and again before a staged update replaces the installed copy.
- An MCP client could read the query history and schema of a connection whose external access was turned off, or that its token was not allowed to reach, by naming the connection directly. Both now go through the same permission check as every other request.
- The MCP server refuses a request whose browser Origin is not on its allow list, which closes a DNS-rebinding route to the local port, and the connection listing no longer names connections you set to AI Never.
- Query parameter values are no longer written to the history database. They were stored in the clear, nothing read them back, and existing ones are deleted on upgrade. The history database is protected at rest, matching the AI chat store.
- Copy Connection String marks the clipboard item so clipboard-history apps leave it out of their history.
- Release and test workflows pin their third-party actions to an exact commit.

## [0.64.0] - 2026-08-10

### Added

- Match Case in the filter operator menu, on every database that can express it. (#2048)
- Oracle SYSDBA and SYSOPER logons, on Mac and mobile. (#2039)
- Oracle in TablePro Mobile, with a Service Name or SID picker. (#2033)
- A workspace rail listing every open connection and database, with its own shortcuts. (#1282)
- Disconnect and Reconnect, from the Database menu, the rail, or the connection list.
- A Database menu, plus Minimize, Zoom, Move Tab to New Window, Show Toolbar, and Customize Toolbar.
- Show Object Icons, to turn sidebar icons off.
- Redshift external schemas now list their tables, marked in the sidebar and opened read-only.

### Changed

- The menu bar is rebuilt on native macOS menus, so every command follows the window you are using.
- `Cmd+F` finds in whatever is in front of you: rows in a table, text in the editor, the CSV inspector.
- Connecting fills the window and names the step it is on, and a failure shows the database's own error.
- Running a query or opening a table replaces whatever that tab was already running.
- Reopening the last session connects the window you land on first.
- A saved pre-connect script no longer runs on an automatic reopen.
- Settings opens in a standard preferences window.
- A tab's subtitle names the database it is bound to, and its toolbar repoints only that tab. (#2026)
- MCP and AI table tools take a `database` argument, so another database can be inspected. (#2026)
- Building from source now needs XcodeGen.

### Removed

- Show Tables Sidebar and Show Favorites Sidebar from the menu bar.
- The "Group all connections in one window" setting. Each connection has its own window. (#1282)

### Fixed

- A tab keeps running against the database it was opened on, so changing database no longer breaks it or writes to the wrong place. (#2026)
- Menu commands act on the selected row, column, and editor, and stay disabled when they would do nothing.
- A reconnect brings every window's tabs back, each in the window it was in.
- Window and tab names follow what the window is showing, and a name you chose is kept.
- Tabs are saved before a session ends, and a window that never loaded tabs no longer deletes them.
- A cancelled or failed connect leaves the window usable.
- A connection unreachable at launch is reopened next time, and reconnects once the server is up.
- Opening a connection that already has a window reuses it, and MCP-opened windows connect.
- Row counts refine to an exact count, and stop when you close the window or leave the table. (#2059)
- Clicking through the sidebar no longer loads tables you have left, or shows the previous table's rows. (#2058)
- Stop cancels reads only, so it can no longer cut off a save or a schema change.
- A brief SSH tunnel reconnect no longer closes tabs, and a dead tunnel offers to retry.
- The JSON view follows the grid's sort, filters, and hidden columns, and updates with every query.
- The editor restores your cursor and selection, and keeps autocomplete after a reconnect.
- AI replies stream smoothly, render markdown as they arrive, and no longer slow the panel down.
- Claude, Gemini, and local models no longer fail on thinking and image settings. (#2031)
- Filters compare text columns as text, match NULL and TRUE literally, and no longer break IS EMPTY. (#2029)
- Alerts, focus, calendars, number formats, and Reduce Motion follow system conventions.
- Oracle connections turn on TCP keepalive, so idle sessions survive. (#2038)
- iPhone and iPad ask for Local Network access only when it is needed. (#2040)

### Security

- Requests to TablePro's own servers require TLS again.
- Updated Sparkle to 2.9.5, patching CVE-2026-47121 and CVE-2026-47122 in the updater.

## [0.63.0] - 2026-08-05

### Added

- Turkish, Vietnamese, Simplified Chinese, and Traditional Chinese translations for the strings that still showed in English.

### Changed

- The Claude Agent provider now lists its tradeoffs: Anthropic's terms decide whether this use is allowed, replies share the limits of your other Claude work, and any API key in your environment is ignored.

### Fixed

- `Cmd+Delete` in the SQL editor deletes to the start of the line again. (#2022)
- `Option+Delete` in the SQL editor deletes the previous word again. (#2022)
- Refreshing a table no longer fails with "Query cancelled" on every second click. (#2021)
- Stopping a query no longer shows a red error or records the query as failed in history.
- Stopping a MySQL, MariaDB, or Redis query no longer cancels the next one you run.
- SQL export no longer writes generated columns into the INSERT statements, so the dump imports cleanly. Covers MySQL, MariaDB, and ClickHouse. (#2023)
- Adding or duplicating a row on a table with a generated column now saves. (#2023)
- Generated columns are now read-only in the data grid. (#2023)
- The data grid header's bottom line no longer cuts through a column comment. It sits on the header's bottom edge. (#2017)
- A sorted column's header no longer draws an extra line and a divider that no other column has. (#2017)
- Selecting a column highlights the full height of its header instead of a band across the middle. (#2017)
- The New Connection window opens in front of the Welcome window on the first try, from every command that opens it.
- Importing a connection URL while a New Connection window is open no longer discards the pasted URL. Each import opens its own window.
- Clicking a foreign key arrow in a query tab's results no longer replaces the tab and loses the query. The referenced table opens in its own tab, and clicking the same reference again returns to it. A tab with unsaved edits is kept the same way.
- A foreign key jump keeps the filters saved for the table you left and applies the hidden columns saved for the table you open.
- Saving a table structure change with more than one connection open now runs against the connection, database, and schema the edited table belongs to, instead of a different one. It stops with an error rather than writing to the wrong place. (#2015)
- Saving on a server that starts sessions read-only no longer fails with "Cannot execute statement in a READ ONLY transaction". TablePro marks the transaction read-write before it writes. Covers MySQL, MariaDB, PostgreSQL, CockroachDB, and Redshift. (#2009)
- Changing Safe Mode in the connection form now applies to an open connection instead of waiting for a reconnect. (#2009)
- A read-only error now says whether the database server or Safe Mode refused the write. (#2009)
- The MCP server's **Default row limit** and **Maximum row limit** now apply to the `export_data` tool. Export ignored both and used a fixed 50,000, so an export with no `max_rows` now returns 500 rows until you raise the default. Export also honours the query timeout, reports when the limit clipped the result, and appears in query history and the activity log. (#2012)
- Exporting a table over MCP no longer fails on SQL Server, Oracle, and Teradata. The row limit now uses each database's own syntax instead of `LIMIT`. (#2012)
- Setting the MCP server's row limits or query timeout to zero or less no longer crashes the app on the next tool call. Out-of-range values are corrected as you type. (#2012)
- AI chat no longer crashes when a tool is asked for a row limit or timeout larger than TablePro can count to. It falls back to the configured limit. (#2012)

## [0.62.0] - 2026-08-02

### Added

- **Claude Agent** provider, which runs AI chat through the Claude Code command line tool so you can use a Claude subscription instead of a metered API key. It answers from your schema when the MCP server is on.
- **Count exactly** next to an estimated row total, to replace the estimate with a real count when you want it.
- Reorder filter rows by dragging the grip on the left of each row, or with **Move Up** and **Move Down** in the row's right-click menu.
- An **On Update** column in the Structure tab for MySQL and MariaDB, so a timestamp column can be set to update itself without writing the SQL by hand. (#2005)
- A **Length** column in the Redis key grid, showing the size Redis reports: bytes for a string, element count for a hash, list, set, sorted set, or stream. It tells you how much a preview leaves out.

### Changed

- The Redis key tree in the sidebar lists keys with `SCAN` instead of `KEYS`, and no longer reads every key's value to draw the tree. `KEYS` blocks the server for the whole scan.
- Redis command arguments now follow the same quoting rules as `redis-cli`, so `\xHH` writes a raw byte and a command you paste from `redis-cli` behaves the same way in TablePro. A command with unbalanced quotes is rejected instead of being guessed at.

### Fixed

- A Redis string key now shows its whole value in the grid. Values were cut at 1,000 characters with `...` on the end, and because that was the only copy the app held, the same cut value reached the JSON tab, Copy JSON, the row inspector, and exports. Editing one of those cells and saving wrote the cut value back to Redis and lost the rest.
- Hash, list, set, sorted set, and stream previews are now valid JSON. They were cut mid-token, so a preview could end in the middle of a key or an escape sequence.
- A Redis key that expires between listing and reading now shows an empty cell instead of the text `(nil)`.
- A Redis value that is not text, such as a gzip or MessagePack payload, is no longer shown as base64 and rewritten as base64 when you save. It now displays as binary, opens in the hex editor, and is written back byte for byte. This applies to the query editor too, so `SET`, `HSET`, `LPUSH`, `SADD`, and `ZADD` keep binary arguments intact.
- Opening a SQL Server table or view that lives outside the default schema no longer fails with "Invalid object name". A table now keeps the schema it was listed under, and switching database no longer leaves the sidebar and the query on different schemas. (#2004)
- Editing a MySQL or MariaDB column no longer drops its `ON UPDATE CURRENT_TIMESTAMP`. Saving a change to any other part of the column, even just its comment, silently removed the clause. (#2005)
- A MySQL or MariaDB timestamp column that keeps fractional seconds now saves. Its default was written as text instead of an expression, so the change was rejected. (#2005)
- Quitting no longer loses unsaved SQL editor tabs. A window with no tabs loaded yet, such as one still waiting on its connection, could erase the saved tabs for that connection, so nothing came back on relaunch. Editors are also saved about a second after you stop typing instead of waiting up to 30 seconds, and a query over 500KB is kept in full rather than restored empty. (#1997)
- Opening a large MongoDB collection no longer hangs. Row counts that back the pagination display now give up after 5 seconds and leave the estimate in place instead of holding the tab.
- Stop now cancels a running MongoDB query on the server, rather than leaving it running until it finishes on its own.
- A MongoDB query that runs out of time now says so, and points at the missing index that usually causes it.
- Running a MongoDB query with no limit no longer pulls the whole collection into memory before applying the row limit.
- Exporting a MongoDB query that has a skip or limit now exports that range, not the whole collection.
- A row count estimate of zero from a table that was never analyzed no longer displays as an empty table.

## [0.61.0] - 2026-07-30

### Added

- **Close All Tabs**, **Close Other Tabs**, and **Close Tabs for Other Databases** in the File menu, bindable in **Settings > Keyboard**. (#1972)
- AI Explain, Optimize, and Fix Error answer with numbered steps and a before/after SQL diff you can apply to the editor. (#1945)
- Create a connection from a project folder, filled in from `.env`, `wp-config.php`, `prisma/schema.prisma`, `config/database.yml`, `docker-compose.yml`, `application.properties`, `application.yml`, or `appsettings.json`. (#1959)
- An AI tool call limit in **Settings > AI**, now 25 per reply instead of a fixed 10, with **Continue** to resume a paused reply. (#1987)
- A pin button on result tabs. (#1982)
- The inspector edits the column, index, or foreign key you select in the Structure tab.

### Changed

- The welcome screen groups Import from Other App, Open Project Folder, Import Connections, and Import from URL into one **Add from Existing** menu, and offers **Try Sample Database** in the connection list.
- A failed iCloud sync on iPhone and iPad names the cause: out of storage, no network, or a rejected change. (#1990)

### Fixed

- The inspector shows the Structure row you selected, not the data row in the same position. Duplicate Row and Copy with Headers no longer act on a data row there either.
- Editing a connection on two devices no longer overwrites the field the other one changed. (#643)
- A per-connection query timeout set on iPhone or iPad no longer stops that connection from syncing. (#643)
- iCloud Sync downloads every page of changes when catching up, instead of only the first. (#643)
- iCloud Sync reports a failed sync instead of always reporting success. (#643)
- A change iCloud rejects no longer stops the rest of its batch from syncing. (#643)
- Connection changes made on the Mac reach the iPhone and iPad app again. (#643)
- A connection synced from iPhone or iPad keeps its safe mode setting on the Mac. (#643)
- A connection's colour tag set on iPhone or iPad no longer overwrites its colour label on the Mac. (#643)
- **Primary Key**, **Nullable**, **Auto Inc**, and the index **Unique** flag now change when you pick a value, and no longer offer Set NULL. (#1991)
- A message sent in the AI panel right after launch is no longer replaced by the restored conversation.
- A PostgreSQL partitioned table is listed once, with its partitions nested under it. (#1984)
- An SSH tunnel that cannot reach the database reports whether the connection was refused or timed out. (#1981)
- The macOS local network prompt says why TablePro needs access.
- An SSH tunnel no longer drops under heavy traffic.
- A `ProxyCommand` line in `~/.ssh/config` is logged as skipped instead of ignored without a word.
- Right-clicking below the SQL editor opens the menu for the result tabs, data grid, or status bar instead of the editor's. (#1982)
- **View > Pin Result** is enabled only when there is a result tab to pin, and result tabs now show in JSON view. (#1982)
- Closing a window asks about unsaved changes in every tab, not just the one on screen. (#1972)
- MongoDB authenticates against the database set on the connection, not the one you are browsing. (#1970)
- Creating a MongoDB database asks for its first collection, so the database is kept. (#1970)
- A MongoDB authentication error names the user and the database it tried. (#1970)
- Exporting a MongoDB collection works again, and `db.getCollection("name")` is accepted in the query editor. (#1971)
- A MongoDB export includes fields that first appear after the opening document. (#1971)
- `postgres`, CockroachDB's `defaultdb`, and Redshift's `dev` are no longer hidden as system databases. (#1967)
- The database a connection is using always shows in the sidebar and the database switchers. (#1967)
- The license activation sheet opens when you click **Activate License**.
- File > New Connection..., ⌘N, and the other File menu connection commands work once a connection is open. (#1975)
- The tooltip on the welcome screen's **+** button shows the shortcut bound to New Connection.
- The AI chat panel stays inside the right panel at narrow widths. (#1956)
- BigQuery `REPEATED` columns (including repeated `STRUCT`) no longer show every element as `null`. (#1963)
- BigQuery `STRUCT` cells show nested structs and arrays as JSON instead of escaped text. (#1963)

## [0.60.1] - 2026-07-25

### Added

- AWS IAM connections have an **RDS Endpoint** field, for when the connection points at a port forward you run yourself and TablePro cannot tell which database is behind it. The MySQL and PostgreSQL profile fields now list the profiles found on disk, like MariaDB already did. (#1432)

### Fixed

- AWS IAM authentication now works through a tunnel. The token was signed for the local forward instead of the database endpoint, so RDS rejected every connection made over SSH, Cloudflare, Cloud SQL Auth Proxy, or SOCKS. A tunneled connection also no longer needs the region filled in by hand. (#1432)

## [0.60.0] - 2026-07-24

### Added

- Connect to PGlite through its socket server (`pglite-server`), with schema browsing, SQL editing, and row editing like PostgreSQL. (#1911)
- In the CSV editor, edit structure from the column-header and row right-click menus and the Edit menu: rename, insert, delete, or change the type of columns; insert or delete rows; split a column by a delimiter or regex and merge adjacent columns, each a single undo step. Deleting columns or rows that hold data asks you to confirm first. (#1469, #1913)
- In the CSV editor, set the delimiter, quote character, escape character, encoding, and line ending from Edit > Set CSV Properties…, then Reload to re-read the file. Switch the first row between header and data with `Cmd+Shift+H`, and files without a header no longer save with a generated header row. (#1469)
- Add llama.cpp and MLX as local AI providers, each pointing at the server's default local endpoint with no API key. (#1777)
- SQL Server Windows Authentication (Kerberos) now connects to servers whose Kerberos realm differs from your Mac's default realm, read from the `[domain_realm]` mapping in your Kerberos configuration. (#1947)

### Fixed

- The object list no longer blanks out and shows a spinner while a schema change refreshes it. A spinner now only appears for a first load or a refresh that runs long. (#1916)
- Saving a change in the Structure tab no longer strips and re-adds the Columns, Indexes, and Foreign Keys counts, so the picker stops shifting on every save. (#1916)
- SSH tunnels using the None auth method now work on iPhone and iPad, including connections synced from the Mac. (#1912)
- Browsing a Trino table no longer fails with a syntax error. (#1936)
- The Authentication method selector no longer shifts position in the connection form when you switch between methods that show or hide the username and password. (#1947)
- Switching schemas no longer flashes the sidebar loading spinner once per open tab. The table list now reloads once per connection instead of once per window. (#1946)

## [0.59.0] - 2026-07-21

### Added

- Trino support through a downloadable native Swift driver. Connect with a username and password or a JWT token, optionally over TLS with a custom CA or client certificate, browse catalogs, schemas, tables, and columns, run SQL, edit rows, and create or alter tables. (#1906)
- SSH tunnels support **None** as an auth method, for hosts that handle SSH auth themselves like Tailscale SSH. (#1907)
- SSH tunnels support keyboard-interactive 2FA, so a server that needs a private key plus a one-time code now connects. TablePro shows the prompt and you type the code. (#1920)

### Fixed

- Copy as INSERT, UPDATE, JSON, CSV, or Markdown now copies only the cells you selected, not the whole row. Copy as UPDATE still keys its WHERE clause on the primary key. (#1929)
- Windows Authentication (Kerberos) to SQL Server now works on macOS. The bundled driver was built without Kerberos support, so every Windows-auth connect failed. (#1918)
- MySQL and MariaDB queries no longer fail after about a minute when a longer query timeout is set. The client read timeout now follows the query timeout. (#1921)
- A dropped MySQL or MariaDB connection no longer re-runs a statement that changes data, so a lost connection can't run an insert or update twice. (#1921)
- The MongoDB, Oracle, Cassandra, and Elasticsearch plugins failed to install on 0.58 with "Bundle failed to load executable". (#1917)
- Plugin install and load failures now name the real cause (wrong architecture, missing dependency, or version incompatibility) instead of a generic error. A plugin that fails to load on demand is reported instead of silently disappearing. (#1915)

### Changed

- AI Chat renders Markdown while the assistant reply streams, including open code blocks, instead of waiting for the reply to finish.

## [0.58.0] - 2026-07-18

### Added

- Connect through a SOCKS5 proxy, set on the connection form's new SOCKS Proxy pane. The proxy resolves the database hostname, so names that only resolve behind it work. (#1882)
- SQL Server connections can use Windows Authentication (Kerberos) on macOS. Sign in with your existing `kinit` ticket, or enter a Kerberos principal and password. Connect by hostname, not IP address. (#1879)
- Teradata support through a downloadable native Swift driver. Connect over TD2 or TDNEGO, optionally with TLS, browse databases, tables, and columns, run SQL, edit rows, and create or alter tables. (#1867)
- The sidebar database tree remembers which databases and schemas you expanded, per connection, so reopening a window keeps them open.
- A Saved Customizations section in Settings lists the tables where you set column layouts or filters, and lets you reset any or all of them.
- Per-table column layouts (widths, order, and hidden columns) sync across your Macs with iCloud when Settings sync is on.

### Changed

- The query result row cap no longer adds a LIMIT to your SQL. The query runs as written and TablePro stops reading at the cap, so a query with ORDER BY no longer returns different rows than you typed. (#1884)
- Settings groups the data grid, pagination, result formatting, JSON viewer, query history, and saved customizations under a new Data tab, and moves recent tables, object comments, and default sidebar layout under General.

### Fixed

- Fixed the split dividers in the Users and Roles, Structure, Server Dashboard, and SQL editor panels not showing the resize cursor on hover, even though they could be dragged. (#1905)
- Fixed a query with a comment after the closing semicolon, such as `SELECT 1; -- note`, running as two statements and failing on the trailing comment. A comment-only query now does nothing instead of erroring. (#1895)
- Fixed duplicating a connection dropping its Cloudflare Tunnel and Cloud SQL Auth Proxy settings and stored secrets.
- Fixed the tunnel panes warning about only some conflicting connection methods. Each pane now lists every one with a button to turn it off.
- Fixed Copy as, Delete, and the Edit menu's copy and delete acting on only the active row instead of the whole cell-range or column selection in the data grid. (#1898)
- Fixed the Edit menu's Copy as JSON copying the wrong rows when the grid was sorted or filtered. (#1898)
- Fixed tables picked in the sidebar showing up unchecked and being skipped when exporting to SQL or MQL. The export sheet now checks them with the format's default options. (#1897)
- Fixed ClickHouse queries showing only a success message with no result table. TablePro now reads what the server returned instead of guessing from the first word, so any query that produces rows shows the grid, including empty results and queries with their own FORMAT clause. (#1886)
- Fixed ClickHouse INSERT statements always reporting 0 rows affected. (#1886)
- Fixed ClickHouse query exports writing an empty file when the query started with a comment. (#1886)
- Fixed a restored window tab sometimes showing a blank name until you switched to it. (#1894)
- Fixed the window title not updating right away after saving a query to a file or opening a favorite into the current tab. (#1894)
- Fixed the SQL editor in a new tab losing keyboard focus after the first couple of characters, which stopped typing until you clicked back in. (#1885)
- Cancelling a SQL Server connection now stops right away instead of waiting for the attempt to finish. A connection also gives up after the login timeout with a clear message, and for Windows Authentication points at the usual Kerberos causes (KDC unreachable, missing SPN, or clock skew). (#1889)
- Fixed MySQL and MariaDB queries ending in ORDER BY showing an empty result instead of a server error. A failure while reading rows was treated as the end of results, so TablePro now shows the error. (#1884)
- Fixed the query result row cap returning a single row when it was set to unlimited. (#1884)
- Fixed SSH tunnels that could accept a connection then go quiet, which showed up as MySQL and MariaDB timing out while reading the server greeting. A tunnel that cannot open its forwarding channel now gives up after 10 seconds and logs the reason. (#1883)
- Fixed connections being reset when a single session opened several at once through one SSH tunnel, which could happen while browsing schemas. (#1883)
- Fixed the connection form's SSH tunnel Socket Path hint always showing the PostgreSQL path. It now shows the right default per database type, such as `/var/run/mysqld/mysqld.sock` for MySQL and MariaDB. (#1902)
- Per-column display formats (Display As) are now kept per table, so two tables with the same name in different databases or schemas no longer share formatting.
- Reopening a table now restores a saved filter's AND/OR match mode instead of resetting it to AND.

## [0.57.1] - 2026-07-15

### Added

- SSH tunnels can now forward to a Unix socket on the remote server, for databases that only listen on a socket. Set the socket path on the General pane, and TablePro forwards to it instead of a host and port, through jump hosts if you use them. (#1871)

### Fixed

- Fixed the right sidebar refusing to resize while a Users & Roles tab was open. The user list now collapses on its own when the tab gets too narrow to hold it. (#1872)
- Fixed dividers that could not be dragged at all: the user list and privilege panes in Users & Roles, the trigger list in Structure, and the metrics and slow query panes in Server Dashboard. (#1872)
- Cancel now stops a connection attempt right away instead of letting it run on in the background. A cancelled connection is also dropped from the last session, so restarting no longer reconnects to a host you gave up on, and it can no longer interrupt a later successful connection. (#1358)
- Fixed a crash that could quit the app when opening or sorting a table whose columns have comments. (#1869, #1880)
- MCP tools no longer stop working after the server sits idle for 15 minutes, or after the MCP server is restarted from Settings. TablePro's bridge now starts a new session by itself instead of reusing a dead one, so agents like Claude Code and Cursor keep working without being turned off and on again. (#1881)

### Security

- Patched CVE-2026-55200 in libssh2, a critical out-of-bounds write that let a malicious SSH server corrupt memory and run code before authentication finished. It affected every SSH tunnel and jump host.

## [0.57.0] - 2026-07-14

### Added

- SurrealDB 2.x and 3.x support as a downloadable driver. Browse namespaces and databases, run SurrealQL, and edit records in the grid. (#1862)
- xAI (Grok) as an AI provider. Paste a key from the xAI Console, or sign in with a SuperGrok or X Premium+ subscription and use no key at all.
- Google Cloud SQL connections through the Cloud SQL Auth Proxy. Turn it on for a MySQL, PostgreSQL, or SQL Server connection, set the instance connection name, and TablePro starts and stops the proxy for you. (#1728)
- Beancount ledger support as a downloadable, read-only driver. Transactions, postings, accounts, prices, and balances read as SQL tables, and BQL runs with a `BQL:` prefix. (#1474)
- **New Query** in the Favorites sidebar **+** menu, which opens an empty SQL query tab.
- Database users, roles, and privileges on MySQL and PostgreSQL, under **View > Users & Roles**. Pick any object from the server down to a single column, see where each privilege comes from, and grant or revoke it. Changes are staged, undoable, and shown as SQL before they run. (#1413)
- **File > Reopen Closed Tab** (`Cmd+Shift+T`) brings back the tab you just closed, and **File > Recently Closed** lists the last 20, kept for 30 days. (#1854)
- Open a database from the terminal. Install the `tablepro` command from **Settings > General**, then run `ddev tablepro` in a DDEV project. Links to a database on your own Mac can be trusted with **Always Allow** and reviewed in **Settings > General**. (#1486)

### Changed

- Query results always open in a result tab, so a single result can be pinned before the next query replaces it. Pin from the tab's context menu or with `Cmd+Option+P`. (#1855)
- Closing a query tab keeps its SQL in **Recently Closed** instead of throwing it away, and the close button shows the unsaved dot for a query you typed into. (#1854)

### Fixed

- Fixed a crash when several tables on the same connection ran queries at the same time.
- Column comments now show in the data grid header as soon as the table opens, and the header grows to fit them. (#1861)
- **Size to Fit** no longer stretches a column of long text past the window. Fitted columns stop at half the visible grid, and every column has a maximum width.
- The username is now optional. Leaving it empty no longer fills in `root`, and lets the database pick its own default the way `psql` and `mysql` do.
- A failed or cancelled connection that uses a Cloudflare tunnel no longer leaves the `cloudflared` process running in the background.
- Pinned results are no longer discarded by **Clear Results**, and a tab holding one is no longer reused to browse a different table. (#1855)
- Quitting now warns about unsaved changes in any tab, not just the visible one. (#1854)

## [0.56.2] - 2026-07-10

### Added

- The JSON field in the row details inspector can now be resized by dragging the handle below it. The height is remembered across rows and app restarts. (#1849)

### Changed

- Data grid column comments now appear directly in column headers when object comments are enabled, instead of only being available from the header tooltip. (#1789)

### Fixed

- MySQL and MariaDB connections that prompt for a password at connect time now ask for a fresh password after an auto-reconnect hits an authentication failure such as `1045` / `SQLSTATE 28000`, instead of looping forever in Connecting with the expired session password.
- Pressing Escape to dismiss the SQL autocomplete popup no longer moves focus out of the editor, so you can keep typing. (#1845)

## [0.56.1] - 2026-07-09

### Removed

- The Oracle Native network encryption connection option. Encryption is now offered to every server and used only when the server requires it, so the option is no longer needed. (#483)

### Fixed

- Oracle now connects to servers that require native network encryption (`SQLNET.ENCRYPTION_SERVER = REQUIRED`), negotiating AES with a SHA checksum automatically like SQL Developer and DBeaver. (#483)
- MongoDB filters and generated edit statements now quote numeric-looking values that would not round-trip, such as `.5`, `1.`, `+7`, `01`, integers larger than 64 bits, and exponents that overflow a double like `1e400`, instead of emitting invalid or lossy JSON. A row whose `_id` is a decimal or exponent string is matched as that string, so delete and update target the right document. Update the MongoDB plugin to get the fix. (#1813)
- Reading a connection password from a command, 1Password, Vault, or AWS Secrets Manager no longer occasionally returns corrupted output from a race while reading the command's output. (#1841)
- The Structure tab filter and column sort now update the grid instead of leaving stale rows on screen.
- The row details inspector now shows the selected row's values, including JSON, when a column value filter is active, and a JSON or serialized value you open now follows the selected row as you move between rows. (#1837)
- Copying, duplicating, and deleting rows now act on the rows you selected when a column value filter is active, instead of the rows sitting at those positions in the unfiltered result. (#1837)

## [0.56.0] - 2026-07-09

### Added

- Custom AI slash commands now sync across your Macs with iCloud Sync.
- Join a team by pasting your invite code where a license key goes, in Settings > Account. Owners manage members and seats on tablepro.app.
- Connections can pull their password from 1Password, HashiCorp Vault, or AWS Secrets Manager at connect time, so the secret is never stored in TablePro.
- Team plan: publish connections to a shared folder for your team, without passwords. Right-click a connection, then Share > Publish to Team Catalog; teammates add the folder under Settings > Linked Folders.
- Team Library: share connections and saved queries with your team through your account. Right-click a connection or use the Favorites sidebar to Publish to Team Library. Teammates see them in their list and sidebar; you manage the library on tablepro.app. Passwords are never included.
- Saved SQL queries and their folders now sync across your Macs. Turn on Saved Queries under Settings > Sync.
- A Recent section at the top of the sidebar lists the last 10 tables you opened per connection and database, and remembers them between launches. Click one to reopen it, or right-click to remove or clear. Off by default; turn it on in Settings > General > Sidebar. (#1352)
- Saving now asks you to confirm before it permanently deletes rows. (#1823)

### Changed

- The sidebar filter now matches table and view names by substring instead of fuzzy matching, and sorts names that start with what you typed to the top. (#1822)

### Fixed

- Typing in the SQL editor no longer crashes the app, and the autocomplete popup appears again as you type. (#1835)
- Deleting many rows at once no longer freezes the app. Multi-row deletes now run as one batched statement instead of one query per row. (#1823)
- Deleting rows from a table without a primary key now matches on every column, so it won't remove other rows that share the first column's value. (#1823)
- Sorting a table column no longer discards your rows-per-page setting. It keeps the page size and returns to page 1 instead of loading the whole table. (#1826)
- Sorting a column no longer fails with a SQL error on tables whose name contains a word like limit or offset. (#1825)
- Elasticsearch connections using Username & Password now show a Password field, so you can set up basic auth on a secured cluster. Update the Elasticsearch plugin to get the fix. (#1816)
- Switching schemas on an Oracle connection no longer hangs on an infinite spinner. Oracle now switches by schema, loads each schema's tables on expand, respects the query timeout with automatic reconnect, and shows an error with a Retry button when a schema fails to load. Update the plugin to get query timeout enforcement. (#1807)
- Resizing a data grid column no longer triggers a sort. Dragging a column edge only resizes it; clicking the header still sorts. (#1815)
- Hidden columns stay hidden, and resizing a column no longer brings them back. Column widths, order, and visibility are remembered per table, kept separately for each connection, database, and schema so tables with the same name don't overwrite each other. A new Reset Columns button in the Columns popover restores defaults. Existing saved column layouts reset once with this change. (#1815)
- Query and filter errors now appear in a banner you can select and copy, with a Fix with AI button, instead of a dialog that cut the message off. The banner sizes to the message. (#1815)
- The filter autocomplete no longer pops up on empty input, and pressing Escape to close it no longer also closes the filter bar. (#1815)
- The editor autocomplete popup drops below the line you're typing instead of covering it, no longer overlaps the Columns and Add buttons, and dismisses when you click anywhere on it that isn't a suggestion. (#1815, #1831)

## [0.55.0] - 2026-07-04

### Added

- iOS: add data to a table from the Shortcuts app. Two new shortcuts, Add Row to Table and Add Rows to Table, pick a saved connection, database or schema, and table, then insert from JSON or CSV. They run without opening the app. (#1788)
- Refresh button in Settings > Plugins > Browse to reload the plugin list on demand. (#1799)
- SQL Favorites: put ;; in a saved query to set where the cursor lands after keyword expansion in the editor. (#1795)
- SELECT queries without their own LIMIT now run with the row cap applied as a real LIMIT on the statement sent to the server, so forgetting a LIMIT no longer pulls millions of rows. The query text in the editor never changes, a query with its own LIMIT is sent as written and not capped, and Execute Query Without Limit (Option+Cmd+Enter, also in the Query menu and the Execute button menu) skips the cap for one run. (#1794)

### Fixed

- The New/Edit Favorite and linked file metadata dialogs no longer open with a large empty area and fields crushed against the right edge. They now use the standard macOS grouped form layout: the query editor spans the full dialog width, the cursor marker hint sits under the editor, keyword validation shows under the keyword field, and the Global option is a checkbox that explains its scope. (#1809)
- Tables and views outside the connection's default schema now open and save correctly when reached through the Quick Switcher, a restored tab, or the MCP table-open tool. These paths used to send unqualified queries, which failed with "Invalid object name" on SQL Server or silently targeted the wrong table. (#1774)
- Quick Switcher opens again on macOS Sequoia. Since 0.51.0 the panel came up invisible on macOS 15, and the toolbar button and keyboard shortcut appeared to do nothing. (#1806)
- Quick Switcher keyboard navigation (Ctrl-J/K and arrow shortcuts) no longer goes dead after the switcher has been opened and closed repeatedly. (#1806)
- Restored table tabs no longer reload all at once or flood failure dialogs on launch. Only the frontmost tab loads immediately; other restored tabs load when you switch to them, and a load failure now shows inline in the tab instead of a dialog. (#1796)
- Execute All Statements now applies the query result row cap to each SELECT in the batch instead of returning every row, and each result tab tracks its own truncation state so Fetch All loads the rest of the result you are viewing. (#1794)
- Queries starting with a comment or with a newline right after the first keyword are now classified correctly: the row cap applies to them, and Safe Mode recognizes such writes and destructive statements instead of letting them through unprompted.
- Enum and set value pickers now populate when the driver reports the values only inside the column type instead of as a separate list.
- The plugin list no longer goes stale. The app now checks the plugin registry for changes at launch, when the plugin browser opens, and before reporting a plugin as missing, so newly published plugins show up and install right away. A registry that cannot be reached now reports a connection problem instead of "Plugin not found". (#1799)
- Dropping a materialized view or foreign table from the sidebar now generates the correct DROP statement instead of DROP TABLE, and drop and truncate statements are schema-qualified. ClickHouse now lists materialized views as their own sidebar section and drops them with the DROP VIEW syntax it requires. (#1800)
- Scrolling no longer goes dead across the whole app after opening an ER diagram and switching tabs while the pointer rests over the canvas. Diagram pan and zoom now handle scroll events on the canvas itself instead of intercepting them app-wide. (#1805)

## [0.54.0] - 2026-06-30

### Added

- Per-tab database picker in the query editor toolbar. Each SQL tab can target its own database without clearing other tabs.
- Single-clicking a table in the sidebar tree opens it in the current tab; double-clicking opens it in a new tab.
- Table and column comments from the database now show in the UI. The sidebar shows a table's comment in dimmed text after its name, the data grid column header tooltip includes the column comment, and the table inspector shows the table comment. Toggle from View > Show Object Comments. Available for MySQL and PostgreSQL. (#1771)

### Changed

- Switching the active database keeps existing tabs open instead of closing them.
- The toolbar, quick switcher, and query editor database pickers follow the sidebar database filter.
- Switching table tabs is faster: filter settings persist off the main thread, and only the active database's table list refreshes.

### Fixed

- Safe mode no longer jumps to the first tab after you confirm a query. The confirmation now stays on the tab you ran the query from. (#1781)
- Switching between sidebar tables no longer leaves extra blank space above the list. (#1675)
- SSH tunnels no longer pin a CPU core after the connection drops. A dropped tunnel is now detected and torn down instead of spinning in its relay loop. (#1769)
- Restored table tabs now load with the current page size instead of the page size from the previous session.
- MSSQL: large `nvarchar(max)` and `text` values no longer truncate to 2048 bytes when copied or viewed. TEXTSIZE is raised at connect time. (#1783)
- Oracle connections with Native network encryption turned on no longer hang for about a minute against servers that do not complete it, such as Oracle 11g. The login now stops after 30 seconds and explains how to turn the option off. (#1746)

## [0.53.0] - 2026-06-25

### Added

- Connections can have multiple tags. Assign them in the connection form and filter the welcome list by tag with Match Any or Match All. (#744)
- Per-column value filter in the data grid. Click the funnel icon on a column header to choose which loaded values to show, across several columns at once. Filters loaded rows without re-querying. (#1454)
- Elasticsearch support: connect to 7.x and 8.x, browse indices, run Query DSL in a console, and edit documents in the data grid. Install from Settings > Plugins. (#1529)
- The connection switcher and welcome list now show each connection's tags and group. (#1323)
- The ER diagram marks relationship cardinality (one-to-one, one-to-many, and optional variants) with crow's foot notation, read from primary keys and unique indexes. Junction tables collapse into a single many-to-many link, with a toolbar toggle to expand them. (#1335)
- Export the ER diagram to SQL. A toolbar button opens a query tab with CREATE TABLE and foreign key statements for the current schema. (#1335)
- Oracle connections have a Native network encryption option, off by default, for servers that require encrypted traffic. (#1746)

### Changed

- The ER diagram uses a more compact layout, keeps foreign-key-linked tables together, and tints each connected group with its own header color. (#1755)
- When an Oracle server drops the connection during login, the error dialog now shows which handshake phase it stopped at (helps diagnose Oracle 11g). (#1746)

### Fixed

- Opening a new query tab now puts keyboard focus in the SQL editor instead of the sidebar filter, so you can type right away. (#1765)
- Raw filters in the data grid now work on document and key-value databases; the typed text was dropped before reaching the driver. (#1529)
- Connecting to Oracle no longer crashes on certain server values during the handshake; a bad packet now fails the connection with an error. (#1746)
- Connecting to Oracle no longer hangs when the server permits but does not require native network encryption; TablePro now connects in clear text by default, like Oracle's own clients. (#1746)
- Following a foreign key into another schema now opens the correct table on SQL Server and Oracle, instead of falling back to the default schema. (#1754)
- Browsing or editing a SQL Server or Oracle table outside the default schema no longer fails with "Invalid object name" or writes to the wrong table; queries now qualify the table with its schema. (#1754)

## [0.52.1] - 2026-06-22

### Added

- Import connections on iPhone. Open a .tablepro file from Files or AirDrop, or use Import Connections in the list menu. Encrypted files prompt for the passphrase, and you choose how to handle duplicates.
- Export connections on iPhone from the list menu. Passwords are left out by default; include them by setting a passphrase that encrypts the file.

### Changed

- Drag-selecting many columns in a wide result set scrolls smoothly instead of lagging.
- The connection Export Options dialog keeps a steady size when you turn on Include Credentials, and saves through the standard macOS save dialog.
- Scrolling large result sets uses less CPU.
- Typing in the sidebar table search stays responsive on databases with thousands of tables.
- The welcome sidebar stays responsive with many connections and nested groups.
- Autocomplete stays snappy on wide SELECT clauses with hundreds of columns.

### Fixed

- SQL autocomplete no longer stops appearing until the app is relaunched; it stays available after switching query tabs and windows. (#1731)
- Oracle connections no longer crash the app when the server sends a message the driver cannot decode; the query fails with a clear error and reconnects. (#483)
- MongoDB TLS handshake failures now report the actual cause instead of always blaming a cipher or protocol mismatch. (#1418)
- The External Clients access level no longer reverts to Read Only after saving and reopening a connection, so MCP clients keep the write access you granted. (#1730)
- Typing fast with the autocomplete window open no longer stalls each keystroke.

## [0.52.0] - 2026-06-19

### Added

- Triggers tab in the table structure view for MySQL, MariaDB, PostgreSQL, SQLite, SQL Server, Oracle, libSQL, and Cloudflare D1, with a filter field, sortable columns, and a read-only view of each trigger's definition. (#1695)
- Create, edit, and drop triggers from the Triggers tab. (#1695)
- Traditional Chinese (繁體中文) language in Settings > General.
- An Add button in the table status bar inserts a new row at the end of the grid and starts editing it.
- DuckDB connections can now reach a remote server over the Quack protocol (experimental). Pick Remote (Quack) in the connection form, enter the host, port, and token. Listing remote tables in the sidebar is not available yet. Needs DuckDB 1.5.3 or later. (#1716)

### Changed

- Selecting a Redis namespace in the sidebar now filters the open view to that prefix with paging, instead of opening a separate tab. (#1701)

### Fixed

- SQL autocomplete now suggests columns for a derived-table or CTE alias. (#1697)
- Redis entries no longer disappear after the connection sits idle. (#1701)
- Redis key browsing now lists and pages through every key in a database or namespace, instead of only the first SCAN batch. (#1701)
- A dropped Redis connection now reconnects on the next command and replays auth and the selected database. (#1701)
- DuckDB VARIANT columns now show their value as text instead of an empty cell.
- A new database group now appears in the connection list right away instead of only after restarting the app. (#1704)
- The SQL formatter keeps nested indentation for UNION, INTERSECT, and EXCEPT inside a subquery, and puts the closing parenthesis on its own line. (#1698)
- Toolbar button tooltips now show each action's real keyboard shortcut and follow your custom bindings. (#1694)
- Deleting a table from the sidebar now removes it from the tree right away on multi-database servers like MySQL and PostgreSQL. (#1714)
- The row detail panel no longer stays blank when a table is opened in a second tab.
- The sidebar filter now stays put when you open another tab.
- Fixed a crash when browsing the database tree on servers with many schemas, such as PostgreSQL.
- Reopening the app no longer shows a "Not connected to database" error when it restores a table tab on a connection that is still reconnecting, such as one over SSH.

## [0.51.1] - 2026-06-16

### Added

- The tree sidebar can filter to only the databases you pick, saved per connection. (#1667)
- Closing a query tab no longer loses unsaved SQL. The next blank query tab for the same connection restores the last closed draft. (#1686)
- A checkbox in the filter panel header turns every filter row on or off at once, with a dash when only some are on.

### Changed

- The filter panel's "Unset" button is now "Clear". It keeps your filter rows and only drops the applied state. To remove the rows, use "Remove All Filters" in the filter options menu.
- A row's right-click menu now has "Apply Only This Filter". The inline per-row Apply button is gone.

### Changed

- Expanding a database in the tree sidebar loads tables first and fills in procedures and functions in the background, so the table list appears after one round-trip instead of waiting for three queries to finish in sequence.

### Fixed

- Expanding or collapsing a database or schema in the tree sidebar while its tables were still loading could crash the app. The tree now updates its rows without rebuilding the outline structure.
- MongoDB filters on `_id` and other ObjectId fields now match. A 24-character hex value is matched as an ObjectId as well as a string, so filtering by `_id` returns the row instead of nothing. (#1682)
- Shift+Arrow in the data grid now starts and extends a cell selection from the focused cell. Cmd+Shift+Arrow extends to the row or column edge.
- Delete key now removes all rows covered by a cell-range selection instead of ignoring it.
- Right-clicking inside a multi-row or cell-range selection no longer collapses the selection first.
- Oracle connections no longer crash during connect when the server sends a short or unexpected handshake packet. (#1683)
- MongoDB filters on `_id` and other ObjectId fields now match. A 24-character hex value is matched as an ObjectId as well as a string. (#1682)
- The sidebar and inspector keep their width per connection, the sidebar its collapsed state, and the inspector its selected tab, across quit and reopen.

## [0.51.0] - 2026-06-13

### Added

- BigQuery datasets can be switched, created, and dropped from the toolbar, Cmd+K switcher, and File menu. (#509)
- Quick Switcher now searches saved queries too, alongside tables, views, databases, and history.
- Quick Switcher scopes: an empty search shows recent items, and Cmd+1 to Cmd+4 browse all tables, databases, or queries.
- Quick Switcher: Option+Return opens a table in a new tab, and right-click opens its structure or copies the name or query.
- Tables already open show an Open badge in the Quick Switcher, rank higher, and Return switches to the existing tab.
- `.psql` and `.pgsql` files now open in the SQL editor like `.sql`. (#1641)
- Session restore brings back each tab's sort, page, cursor position, and column widths, plus the connection's active database and schema. Tabs autosave every 30 seconds, so a crash recovers your last session and reopens its connections. (#1673)

### Changed

- Redis connections now filter with a key-pattern search field and a key-type scope. Glob patterns like `user:*` match server-side across the whole keyspace, replacing the SQL-style filter row that only matched one batch of keys.
- Switcher, menus, and alerts now use each database's own container name: Dataset for BigQuery, Keyspace for Cassandra and ScyllaDB. (#509)
- Quick Switcher highlights matched characters, aligns camelCase and snake_case names better, and ranks items you open often and recently higher.
- Quick Switcher now opens as a Spotlight-style floating panel instead of a modal sheet, with Liquid Glass on macOS 26.
- The sidebar filter, database switcher, and connection switcher now use the same fuzzy matching as the Quick Switcher, so `upv` finds `user_profile_view`.
- Refresh (Cmd+R) now acts only on the focused window's connection instead of reloading every open connection.
- Holding Cmd+R no longer queues a backlog of refreshes; rapid presses collapse into a single reload.
- Switching PostgreSQL schemas now sets the search path to just the selected schema. Unqualified references to "public" objects, such as extension functions, need a "public." prefix while another schema is selected. (#1662)
- The inspector panel can now be resized freely by dragging its divider.
- TablePro now reopens your last session on launch by default instead of the welcome screen. Existing installs move over once; change it under Settings > General > Startup Behavior. (#1673)

### Fixed

- PostgreSQL and Redshift autocomplete now completes tables and columns from schemas other than the selected one, so `SELECT * FROM s2.orders` suggests `s2`'s columns. (#1668)
- Favorite keywords work again. Deleting a connection now also deletes its saved queries, folders, and per-table filters, the confirmation says so, and favorites orphaned by an earlier delete are cleaned up at launch.
- Keyword and SQL keyword autocomplete now work in editors without a connection, and favorites appear in the completion popup immediately.
- Typing a favorite's keyword in the Quick Switcher now finds the saved query instead of ranking it below name matches.
- PostgreSQL databases without a "public" schema now load tables from the first available schema, show the schema selector even with one schema, and count tables across every user schema. (#1662)
- Switching schemas no longer closes open tabs or discards unsaved SQL; the sidebar, schema chip, and autocomplete update to the new schema. (#1669)
- Creating a table now turns the Create Table tab into the new table's tab and shows it in the sidebar without a manual refresh. (#1664)
- Cmd+S in the Create Table tab now creates the table, matching the Save shortcut everywhere else. (#1664)
- Format Query can now be undone with Cmd+Z. (#1645)
- Format Query now formats only the selection when one is active, and the full query otherwise. (#1656)
- Foreign key jump arrows no longer disappear after sorting, filtering, or paginating, and a failed lookup is retried on the next load.
- PostgreSQL foreign keys are now read from the system catalogs, so FK jump arrows appear even when the role does not own the referenced tables.
- Sorting a query result no longer overwrites the SQL editor or an opened `.sql` file; the sort runs as a separate query. (#1645)
- iCloud Sync between the iPhone and Mac apps now uses the Production CloudKit environment, so development builds no longer sync into a separate database.
- Exports no longer fail mid-table on servers with a statement time limit; the export session disables the limit and restores it afterwards. (#1633)
- Quick Switcher no longer shows an empty table list when opened before the schema finishes loading.
- Loading a saved query or history entry from the no-tabs screen now opens it in the current window instead of a second tab.
- Opening a query from history in the Quick Switcher loads the full query instead of a 100-character preview.
- Refreshing a table now reloads its data even when the previous load is still running. (#1637)
- Cmd+R on a table now reloads its rows instead of failing with a query error.
- SQL autocomplete now suggests tables after JOIN across multi-join and multi-clause queries, with tables leading the list. (#1646)
- Large SQL scripts no longer freeze the editor or pin the CPU. Above 2 MB the editor suspends syntax highlighting and inline AI so typing and scrolling stay responsive. (#1652)

### Security

- Imported connections from a deep link or shared file can no longer carry a pre-connect script that runs a shell command on connect.
- External database links now ask for confirmation before connecting, and a password in the link is never saved to the Keychain.
- MCP tools now enforce each connection's external access level, AI policy, and token scope on every request.
- The MCP server now requires a paired token by default, even over loopback.
- An installed plugin's code signature is re-checked right before it loads, so the binary cannot be swapped after the first check.
- MongoDB filter values in the Contains, Not Contains, Starts With, Ends With, and Regex operators can no longer inject query operators.
- iOS validates TLS certificates for MySQL, PostgreSQL, and Redis connections set to a verify SSL mode.
- Database values copied on iOS stay on the device and clear from the clipboard after a minute.
- The iOS home screen widget no longer stores database host and port on disk.

## [0.50.0] - 2026-06-09

### Added

- Cursor as an AI provider: use a Cursor API key or sign in with the Cursor CLI. (#1624)
- Sign in with ChatGPT to run AI chat and inline suggestions without an API key. Existing Codex CLI logins can be imported. (#1617)
- libSQL / Turso connections can open a local database file offline, transactions included. (#1607)

### Fixed

- Default row sort now applies to the first table opened after launch. (#1603)
- Cancelling a SQLite query no longer races a disconnect. (#1610)
- Typing in the query editor no longer erases characters or drops focus, most visible on macOS 15. (#1608)
- The autocomplete popup now filters in place instead of closing and reopening on each keystroke. (#1608)
- Syntax highlighting no longer disappears after formatting a query. (#1612)
- The GitHub Copilot provider no longer shows a Max output tokens field it ignores or leaves a stray model ID field behind.
- Oracle connections with native network encryption no longer crash on a server error; the real ORA error is shown and the connection keeps working. (#483)
- Clicking an already-open table switches to its tab instead of opening a duplicate. (#1613)
- MongoDB now connects over an SSH or Cloudflare tunnel instead of failing with connection refused. (#1621)
- A plugin updated in Settings stays marked Installed instead of showing the Update button again.
- DBeaver connections import from any edition, based on your DBeaver data rather than which app is installed. (#1628)

## [0.49.1] - 2026-06-06

### Fixed

- Default row sort by primary key works again for PostgreSQL and other databases, and the rows arrive already sorted on the first load instead of re-sorting after they appear. (#1603)
- Registry plugins built before 0.49.0 install and load again instead of failing with an invalid plugin bundle error.

## [0.49.0] - 2026-06-06

### Added

- Snowflake support: sign in with username & password (MFA included), key-pair, browser SSO, or an access token; browse and edit data, import CSV and JSON, edit table structure, run scripts, and switch warehouse and role from the toolbar. Snowflake CLI connections can be reused by name. (#1420)
- Import CSV and TSV files into a table: map columns to an existing table or create a new one, with delimiter, quote, encoding, header, and NULL options. (#1568)
- SQL autocomplete completes each segment of qualified names (database, schema, table), loads tables of unopened schemas on demand, resolves alias columns, and suggests the connection's dialect functions.
- Each filter row can be switched on or off and applied on its own; disabled rows stay in the panel. (#1561)
- Importing connections from other apps detects duplicates and lets you replace, add a copy, or skip each one.
- Oracle connections negotiate Native Network Encryption, so servers that require it now connect. (#483)
- Oracle connections follow listener redirects, so RAC SCAN, shared server, and load-balanced setups connect. (#483)
- AWS connections can assume an IAM role through STS, including chained source profiles, external IDs, and custom durations. (#1567)
- Redis connects to Amazon ElastiCache with IAM auth via access key, profile, or SSO. (#1567)
- AWS SSO sign-in from TablePro: an expired session prompts a browser sign-in and refreshes the token. (#1567)
- Cassandra connects to Amazon Keyspaces with AWS IAM (SigV4) auth via access keys, profile, or SSO. (#1567)
- Export and import dialogs remember the last-used format, options, and encoding; cancelling keeps your saved settings, and Reset to Defaults restores the stock options. (#1591)

### Changed

- The results status bar has a divider, balanced margins, and a spinner sized to its controls. (#1569)
- Custom keyboard shortcuts work on non-US layouts, and shifted symbols like Cmd+[ record correctly.
- The Keyboard settings list is grouped by where shortcuts act (Editor, Data Grid, Navigation, Connections), with a reset button per changed shortcut.
- Shortcut conflict detection checks live macOS system shortcuts and editor commands, and allows the same key in the editor and the data grid since focus decides which runs.
- Show Tables and Show Favorites moved to Cmd+Option+1 and Cmd+Option+2; Control+1 and Control+2 belong to macOS Spaces.
- Cmd+N opens a new connection; Manage Connections stays in the File menu.
- First Page and Last Page default to Cmd+Option+Up and Cmd+Option+Down.
- Shortcuts can use function keys (F1 through F12), with or without a modifier.
- AWS connections list the profiles from `~/.aws/config` and `~/.aws/credentials`, and still accept a typed name. (#1567)

### Fixed

- Accepting an autocomplete suggestion replaces the whole typed word; it could leave part of the word behind, turning `mess` plus Tab into `memessage`.
- MongoDB: connecting to Atlas no longer fails with TLS internal error (-9838); the plugin ships the OpenSSL TLS stack again. (#1599)
- DuckDB: the plugin runs DuckDB 1.5.2 again after a rollback to 1.5.0.
- JSON import: a failed import with "Delete existing rows before import" restores the deleted rows.
- JSON import: skip-and-continue no longer inserts duplicate rows after a mid-batch error.
- JSON import: "Stop and Commit" keeps the rows inserted before the error.
- The connection and database switcher focuses its search field even while a filter input is being edited; the filter text is kept. (#1575)
- TablePro no longer shows its icon for .sql, .sqlite, and .duckdb files when it is not their default app. (#1594)
- The JSON results view shows row data right away, follows the row selection, and shows a spinner while large results format. (#1576)
- Double-click or Enter edits a JSON cell inline and opens the hex editor on a blob cell; the chevron still opens the tree or hex editor. (#1588)
- Query results appear as soon as rows return; metadata loads in the background, removing a multi-second wait on slow remote databases. (#1574)
- MySQL and MariaDB queries are editable right away instead of waiting on a separate metadata query. (#1574)
- Status bar buttons no longer get blocked by the bottom-right window resize zone. (#1569)
- VoiceOver reads clear labels for the results status bar controls. (#1569)
- The custom rows-per-page popover points at the page-size menu. (#1569)
- DynamoDB AWS Profile auth reads `~/.aws/config` too and supports `credential_process`, so config-only, SSO, and credential-process profiles work. (#1567)
- Query result columns follow the SELECT order; new columns no longer get stuck at the end of the grid. (#1565)
- JSON file import works again. It failed to load in 0.48.0.
- SQL export quotes empty or malformed numeric values instead of producing invalid INSERT statements.
- SQL Server: logins restricted to one database, such as Azure SQL contained users, now connect; the database is sent during login.
- Custom Copy and Cut shortcuts take effect in the SQL editor.
- The Delete shortcut in the data grid follows a custom binding.
- Find Next (Cmd+G) and Find Previous (Cmd+Shift+G) work in the editor.
- Pagination buttons no longer fire their page shortcut twice.
- PostgreSQL scripts with `DO $$ ... $$` blocks or dollar-quoted bodies no longer fail with an unterminated string error. (#1559)
- AWS IAM connections no longer ask for a password; the same holds for any auth mode that replaces the password, such as a Postgres password file.
- Oracle connection failures show the listener's actual reason instead of a generic message. (#483)
- A connection password read from a command no longer fails when the command finishes quickly.
- A cancelled MCP query returns a cancelled error instead of an invalid-parameters error, and emits an initial progress notification.

## [0.48.0] - 2026-06-02

### Added

- Import a JSON file into a table: an array of objects, newline-delimited JSON, or TablePro's JSON export, mapped to a new or existing table. Pick SQL or JSON from the Import menu.
- The title bar shows the open table's name, with its database and schema below. (#1475)
- iOS: open DuckDB database files and in-memory DuckDB databases. (#1526)
- Save the current query as a favorite from the SQL editor toolbar.
- Select and copy field names and types in the row Details panel.

### Changed

- The plugin interface is now binary-stable, so app updates that add plugin capabilities no longer force installed plugins to be rebuilt.
- Connection list rows show the database name after the host, so look-alike connections are easier to tell apart. (#1535)
- Save as Favorite uses Cmd+D again. The 0.47.0 Cmd+Control+D was reserved by macOS for Look Up.
- Editor toolbar buttons show their keyboard shortcut in the tooltip, updated when you rebind it.
- Window toolbar: connection and database selectors move left as navigation items, Refresh and Save move right. Customized toolbars reset once.

### Fixed

- PostgreSQL: the selected schema stays applied after an automatic reconnect, so unqualified table names keep resolving against it. (#1540)
- Import now finds the Setapp edition of TablePlus and reads its connections. (#1528)
- Favorite keyword suggestions now appear in editor autocomplete. They were dropped before reaching the popup.
- Editor autocomplete refreshes when you switch schema, suggesting the new schema's tables and columns.
- Plugins settings: the unloaded-plugins banner now scrolls instead of pushing the plugin list off screen, shows each plugin's real icon, and only offers an Update button when a compatible build exists. Plugins waiting on a build that publishes automatically no longer show a button that fails.
- Opening a connection right after an app update no longer fails when its driver plugin needs updating. The driver updates in the background and the connection proceeds, instead of showing an error until you quit and reopen. (#1552)

## [0.47.0] - 2026-06-01

### Added

- Previous Page, Next Page, First Page, and Last Page are now in the Query menu. Previous and Next keep their Cmd+[ and Cmd+] shortcuts. (#1490)
- Keyboard control of the sidebar: focus the filter field (Cmd+Option+F) and switch between the Tables and Favorites sidebars (Ctrl+1 and Ctrl+2). Tab or Down moves from the filter field into the list. All rebindable in Settings, Keyboard. (#1490)
- Star a table in its sidebar row to favorite it. Favorites are scoped to the connection, database, and schema, pinned to the top of their section, listed in the Favorites tab, and synced through iCloud when Table Favorites is on.
- A plus button in the Tables sidebar footer creates a new table or view without right-clicking. Disabled while safe mode blocks writes.
- The sidebar can show every database on the server as an expandable tree. Switch between the flat list and the tree in the View menu (Sidebar Layout), and right-click a database or schema to set it active. Set the default for new connections in Settings, General. Applies to MySQL, MariaDB, PostgreSQL, MSSQL, ClickHouse, Redshift; SQLite, Redis, MongoDB, BigQuery keep their existing sidebar. (#139)
- A connection can read its password from a file, environment variable, or command at connect time instead of the Keychain, so scripts can provision it without typing the password. (#1254)
- PostgreSQL: PostGIS `geometry` and `geography` columns render as WKT with SRID instead of raw hex. (#1458)
- Import connections from Navicat: export from Navicat (File, Export Connections), then pick the file under Import from Other App. SSH tunnel and SSL settings carry over, and saved passwords are decrypted during import. (#1485)

### Changed

- Save as Favorite moved from Cmd+D to Cmd+Control+D, leaving Cmd+D free for the system "Don't Save" action. Rebindable in Settings, Keyboard. (#1490)
- The Tables sidebar footer uses native macOS styling. The schema switcher is now a borderless pull-down matching the Favorites footer, and switching schemas goes through the same path as the toolbar so filters and the active tab stay in sync.
- The Maintenance submenu in the sidebar context menu is hidden when no operations apply or the target is read-only, instead of showing an empty disabled menu.
- The window minimum width adjusts to the visible panes, so opening the inspector on a small window no longer pushes content off-screen.
- Destructive queries (DROP, TRUNCATE, DELETE without WHERE) always ask for confirmation, even with Safe Mode off. (#1481)
- Table structure changes, table creation, maintenance, column reorder, and saved data-grid edits follow the connection's Safe Mode and read-only setting. (#1481)
- AI assistant and MCP queries follow the same Safe Mode, read-only, and authentication rules as the editor. (#1481)
- iOS: sheet close, cancel, and confirm buttons use the native iOS 26 button roles, matching system apps like Mail. iOS 18 keeps titled buttons. (#1524)

### Removed

- "Create New Table…" from the sidebar right-click menu. Use the plus button in the Tables sidebar footer instead.

### Fixed

- The Details pane updates when you select a row by clicking, not only with the arrow keys. (#1496)
- Tab and Shift-Tab move focus out of the AI rules field in the connection form instead of inserting a tab. (#1490)
- The cell inspector's Set NULL, Set DEFAULT, copy, and SQL-function actions are now in a right-click menu on each field, reachable by keyboard, Full Keyboard Access, and VoiceOver, not only on hover. (#1490)
- VoiceOver: grid selection changes are announced even when VoiceOver was not already on, the drop and truncate dialog toggles describe their effect, and the favorite query editor is labeled. (#1490)
- Tab moves keyboard focus between the window panes (sidebar, results, inspector). (#1490)
- The license activation sheet focuses the key field on open, the SQL review sheet closes with Escape even while the editor has focus, and the integration token sheet focuses its Done button. (#1490)
- Copy with Headers now has a default shortcut (Cmd+Option+C) instead of appearing in the Edit menu with no key. (#1490)
- VoiceOver reads the column name and current value for each field editor in the cell inspector. (#1490)
- VoiceOver announces the active tab title when you switch between window tabs. (#1490)
- Opening a query tab no longer pulls keyboard focus from the sidebar or another control; the editor takes focus only when nothing else holds it. VoiceOver now labels the SQL editor and the Clear and Format buttons. (#1490)
- The connection form opens with the Name field focused, Return or Down in the welcome search moves to the connection list, and focus returns to the list after a sheet closes, so you can set up a connection without the mouse. (#1490)
- Escape dismisses search-based sheets and popovers (database switcher, quick switcher, column and connection pickers). The first Escape clears the search text; a second closes the sheet. (#1490)
- Running `EXPLAIN` or `EXPLAIN ANALYZE` in the editor opens the plan viewer instead of squashing the plan into one truncated grid cell. (#1480)
- Filtering the data grid keeps you on the keyboard: applying or clearing a filter returns focus to the grid, Return applies the filter, and Escape closes the filter panel. (#1490)
- Opening a table (Return or double-click in the sidebar) moves keyboard focus into the data grid for arrow-key navigation. Arrowing the sidebar still previews tables without taking focus. (#1490)
- Moving a connection into or out of a group syncs across devices instead of leaving it ungrouped on your other Macs.
- Opening a table on a connection with many tables no longer stalls for several seconds while autocomplete and metadata load. Schema introspection runs on separate connections instead of blocking the query that fills the grid. (#1483)
- Cassandra SSL connections with a client certificate now have a Key Passphrase field for an encrypted private key, and report "key is encrypted" or "passphrase is incorrect" instead of a generic handshake failure. The passphrase is stored in the Keychain. (#1487)

## [0.46.0] - 2026-05-28

### Added

- Rectangular cell selection in the data grid, with Shift and Cmd modifiers to extend or add cells, and Cmd+C to copy as TSV. (#1446)
- BigQuery datasets show as expandable nodes in the sidebar instead of one at a time behind a picker.
- OpenCode Zen as an AI provider, with free models when no key is set. (#1400)
- Oracle Database 11g (11.1 and 11.2) now connects. (#1425)
- Oracle connections can use a SID instead of a service name. (#1425)
- Cmd-click a foreign key arrow (or pick Open in New Tab from the right-click menu) to open the referenced table in a new tab. (#1421)
- Favorite a connection from the welcome screen; starred connections appear in a Favorites section at the top of the list. (#1302)
- Text-column cells holding JSON or PHP serialized values open in the structured viewer automatically.
- Add and remove buttons in the table structure editor (Cmd+Shift+N to add, Cmd+Delete to remove), and a labelled add button on empty Indexes or Foreign Keys tabs. (#1319)

### Changed

- The query trash button clears results too, and a Clear Results item on the right-click menu clears results alone. (#1256)
- Inserting SQL from AI Chat opens a new query tab, or fills an empty editor in place. (#1257)

### Fixed

- Safe mode level changes in the toolbar persist as the connection default across reconnects.
- Toolbar customizations persist after closing and reopening a session window. (#1455)
- Pasting rows with commas in a cell keeps each value in its own column and preserves NULL vs the literal text "NULL".
- BigQuery: switching to another table loads its data immediately instead of leaving the grid empty.
- Custom and OpenAI-compatible AI providers work when the base URL ends in `/v1`. (#1400)
- MongoDB: opening a collection no longer crashes on documents containing NaN or infinite numbers. (#1418)
- Connecting after an app update waits for in-progress plugin updates; when no compatible plugin build exists yet, the message asks you to update TablePro. (#1380)
- Failed saved connections show the Test Connection troubleshooting dialog instead of a generic alert. (#1425, #483)
- Oracle connection errors explain the cause in plain language instead of the driver's raw message. (#483)
- AWS IAM authentication with a named profile reads `~/.aws/config` and supports `credential_process`, so SSO, IAM Identity Center, and assume-role profiles work. (#1291)
- Opening a table no longer runs the initial query multiple times before data arrives.
- iOS: Safe Mode setting survives relaunch instead of reverting to Off after iCloud sync.
- iOS: large query results no longer crash the app; the editor keeps the rows it loaded and suggests adding LIMIT.
- iOS: Safe Mode "Confirm Writes" prompts before grid edits and inserts, matching the query editor.
- Redshift: schema switching, table search, and contains/starts with/ends with filters now work. (#1439)
- MCP server: turning on Require Authentication no longer hangs the first request, generates a default token if needed, and shows it once. (#1093)
- The Generate Token sheet focuses the Token Name field on first open. (#1093)
- Double-clicking a CSV or TSV file when TablePro is closed opens the file directly. (#1443)
- Opening a `.sql` file names the tab after the file instead of "SQL Query". (#1220)
- Server Dashboard shows the Slow Queries panel, with a draggable vertical split and remembered divider positions. (#1464)
- Data grid row context menus now copy the clicked or focused cell value for Copy, while Copy Rows still keeps the full-row TSV action.
- Opening a table in a new tab now restores saved hidden columns before the first load, so the initial query matches the visible column set.
- The JSON detail popover now shows long string values up to 300 characters in the tree view instead of cutting them off at 80.
- Restoring or previewing a table no longer leaves the Tables sidebar spinner stuck after the table list has already loaded.

## [0.45.0] - 2026-05-26

### Added

- Cloudflare Tunnel: connect to a database behind Cloudflare Access. TablePro starts and stops `cloudflared access tcp` per connection, the same way it manages SSH tunnels, with browser sign-in or a service token. Needs cloudflared (`brew install cloudflared`). (#1285)
- Fill Column: right-click a column header to set one value across all loaded rows. The fill is staged like a normal edit, and one undo reverts it. Not available on primary key columns. (#1304)
- AWS IAM authentication for PostgreSQL and MySQL on RDS and Aurora. Pick AWS IAM in the connection's Authentication field with an access key, named profile, or SSO. TablePro generates a fresh token on every connect and requires SSL. (#1291)
- Date picker for date, datetime, timestamp, and time cells, from the chevron button. Double-clicking still edits the cell as text, and the picker keeps the value's format, fractional seconds, and timezone offset. (#1405)
- Pagination bar for table tabs with a rows-per-page menu (5, 10, 20, 100, 500, 1,000, All rows, or custom) and First, Previous, Next, and Last buttons. (#1364)
- Click the page indicator in the pagination bar to jump to a specific page. (#1364)
- Pagination now appears for filtered tables with an unknown total row count, instead of showing only the first page. (#1364)
- First Page and Last Page keyboard actions, unbound by default and assignable in Settings > Keyboard. (#1364)
- JSON and JSONB cells display pretty-printed by default, keeping your key order and exact numbers. Viewing or reformatting no longer marks the row changed, and saving no longer reorders keys or rounds large integers.

### Fixed

- Changing the editor or data grid font size in Appearance settings now applies immediately and persists across relaunch, with no orphan custom themes left behind. (#1381)
- Installing or updating a plugin right after updating TablePro now refetches the plugin list first, so it no longer fails against a stale cached list. (#1380)
- Pressing Esc to close the Raw SQL filter suggestions, or to clear a search field, no longer also exits fullscreen. (#1403)
- Connecting an OAuth-capable MCP client like Claude Code with an invalid or expired token now shows a clear error instead of "Invalid OAuth error response". (#1409)

## [0.44.0] - 2026-05-23

### Added

- Import connections and passwords from DataGrip, including SSH tunnels and SSL settings. The source app doesn't need to be running. (#1374)

### Changed

- Active Connections is now a searchable toolbar popover instead of a modal dialog. (#1350)

### Fixed

- Connecting to a PostgreSQL-compatible engine without the pg_matviews catalog (such as db9.ai) no longer fails to load tables. (#1383)
- Filtering a table now updates the row and page counts to match the filtered result, instead of the whole-table totals.
- Reopening a table restores the filter you had applied, per connection. Removing or clearing a filter is remembered too, so an unfiltered table reopens with no filter. (#1347)
- Quick switcher panel height now fits its results instead of leaving empty space below short lists. (#1349)
- Importing connections from TablePlus brings over saved passwords again, after a recent release looked under the wrong keychain name.
- Importing an SSH connection from TablePlus no longer fills in a fake private key path when no key was selected, and skips empty TLS certificate paths.
- Importing from DBeaver no longer shows an unnecessary keychain permission warning, since DBeaver stores passwords in its own file.
- Raw SQL filter now suggests columns and keywords at every position, including after AND and OR, instead of only the first. (#1346)
- Plugins left incompatible after a TablePro update now update quietly in the background instead of showing a premature "could not be loaded" alert. You are notified only when no compatible version exists yet. (#1322)
- A plugin you download and install by hand is no longer blocked by macOS Gatekeeper once its signature is verified. (#1322)
- Clicking a table now replaces the active tab instead of opening a new one when you have multiple tabs open. A new tab still opens for unsaved edits, an applied filter, or sorting; double-click always opens a new tab. (#1348)

## [0.43.3] - 2026-05-22

### Fixed

- Fixed a crash when adding a row while a cell editor or value viewer was open (#1378)

## [0.43.2] - 2026-05-22

### Changed

- Hiding a column now also drops it from the query, so tables with one heavy column load faster. The primary key is always fetched so editing still works

### Removed

- Removed the embedded database CLI terminal. Use your system terminal for command-line access to your databases.

### Fixed

- Opening a connection no longer crashes when its database plugin is older than the app; outdated plugins now update automatically (#1371)
- Safe mode no longer resets when you open another table; it stays set for the connection until you change it (#1351)
- Reassigning the Execute Query, Execute All Statements, and Cancel Query shortcuts now takes effect and shows in the Query menu (#1357)
- Custom shortcuts now require a modifier key, so a plain key like Space is no longer silently ignored (#1357)
- Cancelling a pending connection no longer lets the abandoned attempt overwrite a later successful one to the same database (#1358)
- Cancelling a pending SSH connection now closes its tunnel instead of leaving the port open (#1369)
- Importing connections from DBeaver now brings over the username (#1355)
- Copying rows now includes only the visible columns, in their current order (#1354)
- The query shown in the editor when you open a table now matches the query that actually runs
- Large text columns are no longer truncated to 256 characters when browsing a table, so editing a cell can't save a shortened value

## [0.43.1] - 2026-05-20

### Added

- Right-click a column header to copy all its loaded values (#1325)
- The row "Copy as" submenu adds CSV, CSV with Headers, Markdown table, and an IN clause for `WHERE id IN (...)` lookups (#1325)
- A plugin update that arrives while a connection is open installs when you close the connection or quit, instead of being blocked
- Settings > Plugins shows a badge with the count of rejected plugins and available updates
- Connections whose driver plugin failed to load show a yellow warning triangle in the welcome list
- A rejected driver plugin shows an inline banner with an Update Plugin button in the connection form

### Changed

- A plugin that fails to load no longer interrupts launch with an alert. The app posts a notification and lists rejected plugins in Settings > Plugins with Update Now and Remove buttons (#1322)
- Rejected plugins auto-update from the registry in the background, retrying with backoff until they load (#1322)
- The app installs the plugin binary built for its own version, even when the registry holds binaries for other versions (#1322)
- Double-click or press Return on a read-only result cell to open a selectable text viewer. JSON columns open a viewer popover and BLOB columns open the hex viewer (#1336)
- `Cmd+C` copies the focused cell when one row is selected and a cell has focus; otherwise it copies the selected row(s) as TSV. `Cmd+Shift+C` always copies row(s) as TSV. "Copy with Headers" stays in the Edit and row context menus (#1332)
- `Cmd+F` toggles the filter panel on a table and opens Find in the SQL editor. The old `Cmd+Shift+F` filter shortcut is removed

### Fixed

- Fixes the recurring "Plugin was built with PluginKit version N, but version M is required" error after app updates. Rejected plugins now recover without manual steps (#1322, #1237, #923, #912, #443)
- DuckDB spatial `GEOMETRY` columns show as WKT instead of NULL (#1324)
- DuckDB `HUGEINT` and `UHUGEINT` keep full precision and no longer crash on negative values
- DuckDB streaming results respect the row cap and show `TIMESTAMPTZ`, `TIMETZ`, and `GEOMETRY` instead of NULL
- DuckDB schema reads handle apostrophes and concurrent schema switches
- DuckDB ENUMs in schemas other than `main` resolve correctly
- DuckDB `DATE` and `TIMESTAMP` BC years show a leading minus
- `.db`, `.db3`, `.s3db`, `.sl3`, and `.sqlitedb` files open from Finder (#1327)
- DynamoDB SSO connections work with `sso-session` profiles right after `aws sso login`, with no extra AWS CLI command (#1333)

## [0.43.0] - 2026-05-18

### Added

- Import connections from Beekeeper Studio, including encrypted passwords and SSH bastion hosts
- Schema picker at the bottom of the Tables sidebar to switch the active schema (#1296)
- Inline dropdown picker when editing ENUM and SET columns across MySQL, MariaDB, PostgreSQL, ClickHouse, DuckDB, and MongoDB JSON-schema enums (#1283)
- Filter rows show an enum dropdown for `=` and `!=` operators on enum columns (#1283)
- CSV/TSV inspector: edit cells, filter, sort, add/remove/rename columns, undo/redo, auto-reload on external changes; large files stream from disk (#1259)
- iOS: SQL Server connections via FreeTDS over TDS 7.4, with schema browsing, data browser, search, filter, pagination, and explicit transactions
- iOS: Settings > Sync shows last sync time with Sync Now and Refresh from iCloud actions

### Changed

- Drivers populate allowed enum values directly in column metadata instead of parsing them downstream
- PluginKit ABI bumped to version 13; all registry plugins need to be re-tagged
- New PostgreSQL, MySQL, MariaDB, SQL Server, Redshift, and CockroachDB connections default to Preferred SSL mode, matching the native client library defaults
- MySQL and MariaDB Preferred mode now does a 2-pass connect: tries TLS first, falls back to plaintext only on SSL handshake errors (auth and network errors are not retried)
- SSL pane shows per-engine guidance and warns inline when the driver has no TLS fallback for Preferred mode
- Connection failures caused by SSL handshake errors now show a structured message naming the cause and recommending an SSL Mode to switch to, with credentials redacted from the raw driver response

### Fixed

- Import from other apps now detects TablePlus, Sequel Ace, and DBeaver via LaunchServices, so newly installed apps are picked up before they have been opened (#1305)
- ClickHouse and other HTTP-based drivers can now connect to plain-HTTP servers addressed by DNS hostname (#1316)
- Import from TablePlus now reads passwords from the keychain correctly instead of returning empty
- Port numbers no longer render with a thousand separator under locales that use a dot as a digit separator
- New query tab (Cmd+T) no longer jumps focus back to the previous table tab on SQLite and other file-based databases (#1313)
- File-based databases (SQLite, DuckDB) no longer flash the sidebar table list on window focus; external changes are picked up via the file watcher instead
- PostgreSQL connections to AWS RDS, Cloud SQL, Azure, and other hosted Postgres no longer fail with "no pg_hba.conf entry for host" (#1298)
- Oracle SSL/TCPS settings from the SSL pane are now respected; previously every Oracle connection was plain TCP
- Cassandra SSL settings from the SSL pane are now respected; previously every Cassandra connection was plain TCP
- MySQL and MariaDB Preferred mode no longer fails against Cloud SQL, Azure Database, and other hosted MySQL servers that require TLS

## [0.42.0] - 2026-05-16

### Added

- CockroachDB support over the PostgreSQL wire protocol, with a Connection Options field for libpq routing (#1226)
- AI Chat: OpenAI Responses API for GPT-5 and Codex with a collapsible Thinking panel, reasoning effort picker, curated model picker, strict tool schemas by default, and image input via paste or drop (HEIC/TIFF/BMP converted, EXIF/GPS stripped) (#1112)
- AI Chat: Claude extended thinking on Opus 4.7, Sonnet 4.6, and Haiku 4.5 (#1112)
- iOS: SQL Server connections via FreeTDS over TDS 7.4, including data browser, search, filter, and pagination with SQL Server syntax
- iOS: Settings > Sync shows last sync time with Sync Now and Refresh from iCloud
- Settings > Data Grid > Default row sort opens tables sorted by primary key or first column (#1284)

### Changed

- Database switcher is now a toolbar popover with active-row checkmark, search, Refresh, and an engine-aware New Database footer (⌘N and ⌘R bound globally)
- New Database and Drop Database use native sheet and confirmation dialogs

### Security

- AI Chat: destructive operations (DROP, TRUNCATE, ALTER...DROP) always prompt for approval; Silent mode and Always Allow no longer bypass the check

### Fixed

- AI Chat: Gemini tool calls no longer fail with 400, `thoughtSignature` round-trips after tool runs, and DeepSeek V4 thinking is captured across turns
- AI Chat: GitHub Copilot tool registration accepts optional fields
- MySQL/MariaDB: `BIT(N)` columns display as decimal numbers instead of raw bytes (#1272)
- Structure tab: Refresh and ⌘R show external schema changes on Columns, DDL, and ClickHouse Parts (#1281)
- Query editor: Enter and ⌘+Enter work after accepting an autocomplete suggestion, and double-click no longer closes the window (#1278)
- Query editor autocomplete reflects external column renames after Refresh
- ClickHouse, BigQuery, CloudflareD1, LibSQL, Etcd, and DynamoDB: long-running queries honor Settings > Query timeout instead of failing at 30 seconds (#1267)
- MongoDB: connection form shows the Username field so auth-enabled servers stop failing with "requires authentication"
- MongoDB: deleting a host from the multi-host editor keeps the list interactive (#1293)
- SQL import: PostgreSQL dollar-quoted function bodies parse correctly, and statements are no longer dropped when the database is slower than the parser (#1264)
- SQL export: views, materialized views, and foreign tables emit the matching `DROP` (#1264)
- iOS: connections, groups, and tags survive TestFlight and App Store updates

### Removed

- Help > Report an Issue; the menu item opens GitHub Issues in a browser

## [0.41.0] - 2026-05-13

### Added

- File > Backup Dump… and Restore Dump… for PostgreSQL and Redshift, with live progress, cancel, and SSH tunnel reuse (#1211).

### Changed

- Plugin format updated. Older plugin builds no longer load; reinstall plugins from the registry after updating.

### Fixed

- Redis: "Required (skip verify)" SSL mode now actually skips certificate verification, so Upstash and other untrusted-CA endpoints connect (#1247).
- MSSQL: SSL mode setting now affects the connection. Previously every mode was silently ignored.
- MongoDB: "Required" and "Verify CA" SSL modes connect to self-signed and untrusted-CA servers instead of failing.
- MongoDB: connecting no longer crashes with `dispatch_sync called on queue already owned by current thread` (#1249).
- MongoDB: TLS handshake to Atlas no longer fails with `internal error (-9838)` on macOS 26.
- MongoDB: importing a connection URL with no database path now works for Atlas users restricted to one database.
- MySQL: CA certificate is no longer loaded when the SSL mode skips verification, matching PostgreSQL.

## [0.40.3] - 2026-05-13

### Fixed

- AI Chat: scrolling stays smooth on long conversations and stream completion no longer briefly hides the chat. (#1239)
- AI Chat: starting a new conversation no longer carries context from the previous one.
- PostgreSQL: connecting to servers older than 9.3 no longer fails on schema load. (#1240)
- MySQL: EXPLAIN now offers a plain variant that works on every version.
- MSSQL: editing a view on SQL Server 2014 or earlier no longer fails with a syntax error.
- Cassandra: connecting to a 2.x server now shows a clear unsupported-version message instead of failing on sidebar load.
- MongoDB: connecting to servers older than 3.4 no longer fails on the database listing.
- ClickHouse: the index sidebar no longer fails on versions older than 19.17.

## [0.40.2] - 2026-05-12

### Added

- Right-click Set Value on date, datetime, and timestamp cells now offers `CURRENT_DATE`, `CURRENT_TIME`, `NOW()`, and `CURRENT_TIMESTAMP`, filtered by column type.
- Welcome screen left pane gains an Import from Other App button.

### Changed

- Row numbers in the data grid continue across pages and the `#` column auto-sizes to fit the widest visible number.
- Date, datetime, and timestamp cells use the standard inline text editor; the popover date picker is removed.
- Foreign key preview popover follows the selected row as you arrow up or down.
- The connection window shows the connecting state inline with a Cancel button.

### Fixed

- Closing the connection window during a slow connect no longer leaves a stuck "Connecting…" window or a stray failure alert (#1185).
- Cmd+Z while editing a cell now undoes typing in the editor; pressing it after dismissing the editor no longer crashes.
- Cmd+Z right after Add Row no longer leaves a stranded editor floating over the removed row.
- Editing a NULL cell and dismissing without typing no longer flips the value to an empty string.
- Double-clicking another cell while editing no longer delays the new editor or drops pending changes on the previous one.
- Double-clicking an enum, set, or boolean cell now opens the inline text editor; the chevron still opens the picker popover.
- Chevron-accessory cells (enum, boolean, JSON, blob) no longer truncate short values that fit the full cell width.
- DATE columns no longer render a phantom `00:00:00` time suffix.
- Adding a new row no longer renders the row on top of the auto-opened cell editor mid-animation.

## [0.40.1] - 2026-05-12

### Changed

- Quick Switcher matches the Open Database dialog and shows a Recent section per connection.
- Connection Switcher and SQL Preview open as sheets so they work from the toolbar, overflow menu, and keyboard shortcuts.
- Filters button moved out of the toolbar; the bottom-bar Filters control remains.
- Welcome screen drops the Import Connections button; both import flows remain in the + menu.

### Fixed

- Toolbar overflow menu entries now fire their action when the window is narrowed.
- SQL Preview no longer freezes when previewing a very large batch.
- Quick Switcher crash on macOS 26.
- Registry updates for bundled drivers (ClickHouse, Redis) now persist after restart.

## [0.40.0] - 2026-05-12

### Added

- Vim mode in the SQL editor (motions, operators, text objects, registers, macros, marks, search)
- Sidebar groups views, materialized views, foreign tables, procedures, and functions; Show DDL opens in a new tab (#1038)
- iOS: Live Activity for running queries
- iOS: multi-window on iPad
- iOS: Face ID / Touch ID / Optic ID app lock with idle timeout
- iOS: background iCloud sync
- iOS: Connection Info tab
- iOS: Cmd+F focuses search; search text persists across kill
- iOS: VoiceOver delete actions; Create button on empty Groups/Tags; No Results empty state; alert when active connection is deleted mid-session
- iOS Settings: iCloud Sync, Rows per Page, Default Safe Mode, Hide query in Live Activities
- MCP Setup adds Zed

### Changed

- Wide-table scroll faster (max main-thread stall 3.5s to 1.3s); display cache 50k rows / 64 MB
- Sidebar: white tint on selected row; per-section count removed
- Edits in one window no longer refresh unrelated windows (favorites, history, linked folders)
- iOS: Vietnamese localization complete
- iOS: centered nav title dropped on connection tabs
- iOS accessibility: combined VoiceOver row labels, icon-button labels, badge size caps
- iOS: SQL editor uses the system keyboard input view; Edit Connection moved to the nav bar
- PostgreSQL SQL export round-trips foreign keys and sequences cleanly (#1114)
- SQL import parser streams large files (#1114)
- AI inline-suggestion debounce configurable (default 500 ms)
- Copilot LSP: 10s shutdown cap; quarantine attribute stripped
- MCP HTTP: 30-second SSE keep-alive
- AI providers: 5s timeout, known-model fallback, model list through Claude 4.7
- AI Chat: per-tool access modes; duplicate slash command names rejected
- AI Chat views: native button styles, semantic colors, 8-pt grid, a11y labels
- Translucent surfaces honor Reduce Transparency and Increase Contrast
- Result grid: direct-draw cells on a layer-backed view
- Plugin contract: typed binary cells across all engines (#1188)
- Double-click and Return on a binary cell open the hex editor
- Plugin registry cache moved to `~/Library/Caches`
- Plugin install off the main actor; signing reads team id at runtime
- Restart TablePro banner gains Quit & Reopen; state in-memory only
- Default PluginKit escape no longer escapes backslashes

### Fixed

- Vim: Shift+J joins lines; `w`/`W` no longer overshoot; Esc switches mode after `;` (#1222)
- AI Chat: Copilot Agent mode persists across turns
- AI Chat: streaming no longer hangs at 100% CPU; pre-tool text shows above the tool card; native Markdown renderer (#1205)
- AI Chat: `@` mentions handle emoji at the cursor
- AI Chat: Fix Error prompt uses the database display name
- iOS: data browser no longer flashes No Data during reload
- iOS: row detail pager crash on filter
- MySQL/MariaDB: `BINARY(N)`/`VARBINARY(N)` route to blob editor; numeric/date/time render as values; stable JSON detection
- Data grid chevrons refresh on editability change and dim on deleted rows
- Welcome window opens reliably on launch and Dock click
- Plugin upgrades for built-in drivers persist after restart (#1192)
- Plugin install: end-to-end install lock; no continuation leak; multi-bundle ZIP rejected; auto-update preserves concurrent rejections
- Built-in plugins enforce the PluginKit version check
- Query cancelled alert no longer appears on tab supersession, refresh, or teardown
- Structure tab: tinting repaints on edit, delete, undo, save, discard; right-click Undo Delete; dropdown columns enter inline edit; Cmd+Shift+N adds a row
- Structure view: switching Columns / Indexes / Foreign Keys no longer shows stale data (#1110)
- Create Table: foreign-key and index-type columns render as dropdowns
- Sidebar tables load after a slow connect
- SQL Server: `USE <database>` switches DB; IDENTITY skipped on INSERT; default schema from `SELECT SCHEMA_NAME()`; DATETIME round-trips as ISO 8601
- Toolbar database/schema chip correct on connect
- Safe Mode silent: Cmd+Return no longer double-fires
- LSP `cancelRequest` no longer leaks continuations
- Schema provider no longer leaks via throwaway coordinator
- Reconnect-then-disconnect no longer writes into a tearing-down coordinator
- Sync coordinator: no overlapping tasks; `syncNow` is re-entrant-safe
- Failed connections-file save aborts dependent steps; form stays open with error
- iCloud sync: decode failures skip the record/category and log; cloud copy preserved
- Keychain reads distinguish cancelled prompts, failed biometrics, and not-found
- Terminal PTY writes retry on `EINTR`
- MCP HTTP: structured internal-error envelope on encode failure
- Closing the last window no longer flashes Connection lost
- Smart-quote and dash substitution in cell editors and filter inputs
- Connecting one window no longer fetches tables in unrelated windows
- Foreign-key navigation from a tab with unsaved edits opens in a new tab without wiping the original
- SQL import: tables sidebar refreshes; PostgreSQL Disable foreign key checks; identity columns and dollar-quoted blocks round-trip (#1114)
- PostgreSQL/Redshift: schema picker no longer hides `pg*` user schemas
- Connection-only payloads no longer create an empty `Query 1` tab
- Import from Other App: Cancel button stops the keychain prompt loop (#1134)

## [0.39.1] - 2026-05-08

### Added

- AI Chat: tool calling with per-card approval, Ask / Edit / Agent modes, and 7 providers (Anthropic, OpenAI, OpenRouter, Gemini, Ollama, GitHub Copilot, custom OpenAI-compatible)
- AI Chat: `@` mentions for Schema, Table, Current Query, Query Results, and saved queries
- AI Chat: slash commands (`/explain`, `/optimize`, `/fix`, `/help`) plus user-defined commands
- AI Chat: inline model picker with per-turn model attribution
- AI Chat: per-connection rules for the assistant
- Linked SQL Folders: two-way sync between Favorites and a folder of `.sql` files
- Database type chooser sheet for new connections
- Connection URL import in the database type chooser

### Changed

- iOS: streaming data layer for large queries
- Toolbar shows a tinted engine icon to distinguish windows on the same database (#1044)
- XLSX export is free
- Safe Mode is free
- Favorites sidebar is connection-scoped
- Connection Form: sidebar navigation with native toolbar actions
- "Read-Only" / "Read-Write" renamed to "Read Only" / "Read & Write"
- ER diagram nodes scale with system text size
- Welcome, Connection Form, and Integrations Activity use SwiftUI scenes

### Fixed

- App fails to launch on 0.39.0 with errno 163 "Launchd job spawn failed". Production entitlements shipped a literal `$(AppIdentifierPrefix)` placeholder in `keychain-access-groups` because `codesign --entitlements` does not expand Xcode build variables. Reverted to the hardcoded team prefix; personal-team contributors still use `TablePro.Debug.entitlements` (#1104)
- "MariaDB plugin not installed" prompt for built-in lazy drivers
- Cmd+K Quick Switcher schema selection on SQL Server and Oracle
- iOS: crash opening some MySQL tables
- iOS: silent timeout on `.local` and local-network addresses
- iOS: row list "Index out of range" crash on shrink (#1094)
- iOS: out-of-range port crash on MySQL, PostgreSQL, Redis (#1094)
- IME editor jump after committing words like "测试" (#1012)
- Cmd+T tab focus flash
- Cmd+X with no selection now cuts the line (#1075)
- Cmd+A on a query with a trailing newline (#1075)
- Editor window size, position, and zoom across launches
- Personal Apple Developer team builds (#1020)
- SSH auth-failure alerts labelled the wrong cause (#1005)
- TOTP codes rejected across rotation boundary
- SSH Password against keyboard-interactive-only servers (#1005)
- SSH Password + Google Authenticator (#1005)
- Up/Down arrow at end-of-document caret
- Caret line-number color in the gutter
- Cmd+Left/Right at end of a line without a trailing newline (#1007)
- Multi-window tab persistence dropped all but one tab on relaunch
- Filter autocomplete focus on Full Keyboard Access
- Toolbar database name on relaunch
- Cmd+K database switch reverted in Cmd+T and other paths (#1043)
- AI provider Test Connection showed `unsupported URL` on draft endpoint
- Connection Form coordinator rebuilt on every parent re-render (#1102)
- MongoDB SRV connection strings include the port (#1101)
- AI Chat composer: IME, scroll bar, Shift+Return (#1100)
- AI Chat tool roundtrip limit raised 5 → 10 (#1096)
- AI Chat per-connection rules CloudKit sync (#1098)
- AI Chat Retry button on non-recoverable errors
- AI Chat code blocks without a language tag
- AI Chat Insert button focus
- MCP errors surface readable messages (#1095)
- Data grid column header inset
- Toolbar connection status left inset

## [0.38.0] - 2026-05-04

### Added

- Welcome window: "Check for Updates" link next to the version number
- Window menu: dedicated Integrations Activity window for the MCP activity log and connected clients. Sidebar, native search, filter, refresh, export. Position remembered across launches
- Sample database (Chinook) bundled. Open from welcome screen with one click; reset via File menu
- Connection string detection: paste a `postgres://`, `mysql://`, `redis://`, or `mongodb://` URL to auto-fill the form
- MCP: protocol versions `2025-06-18` and `2025-11-25` (in addition to `2025-03-26`). Includes structured tool output (`structuredContent`), tool annotations (`readOnlyHint`, `destructiveHint`, etc.), `completions` capability, and streaming progress notifications via `notifications/progress`
- MCP: pairing redirect carries `error=denied` when the user clicks Deny
- MCP: re-pairing the same client name revokes the previous token
- Oracle 10G password verifier auth, matching DBeaver/JDBC/sqlplus (#483)
- Oracle Test Connection: diagnostic sheet on auth failure with copy-able info, suggested actions, and an issue link
- Oracle connection negotiation matches python-oracledb 23ai (TTC4 boundary, TTC5 token/pipelining/sessionless, OCI3 sync, dequeue selectors, sparse vectors)
- SSH tunnel resolves `~/.ssh/config` host aliases at connection time, with full `ssh_config(5)` semantics: glob `Host` patterns, all `Match` types, `ProxyJump`, hostname canonicalization, `Include`. Live (no app restart). Applies to primary host and jump hosts (#977)

### Changed

- Welcome window aligned to macOS HIG: subtle drop shadow on the app icon (no accent glow), dynamic text styles, "Sponsor" button removed, "Create connection" uses the bordered style, toolbar `+` / new-group buttons gain a hover background, native window vibrancy via `NSVisualEffectView`
- Settings > Integrations is a flat preferences pane per macOS HIG. Activity log and connected-clients moved to the new Integrations Activity window; setup snippets to a "Connect a Client…" sheet
- MCP: idle session timeout 5 → 15 minutes
- MCP: server, stdio bridge, and protocol dispatcher rewritten for spec compliance. Public API of `MCPServerManager` and the on-disk handshake format unchanged; clients do not need to re-pair
- Security: non-syncing keychain items use `kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly`. Keeps local-only secrets out of unencrypted device backups. Existing items keep their accessibility class until you re-save
- Settings > Sync > Passwords: caption clarifies the toggle only affects new saves

### Removed

- SSH `useSSHConfig` per-connection toggle. `~/.ssh/config` is always consulted now; explicit form values still take precedence
- Legacy-keychain migration and password-sync-state migration. Both violated Apple's Data Protection keychain contract on sandboxed macOS and corrupted credentials. Stale items in the legacy keychain can be cleaned via Keychain Access

### Fixed

- Welcome / connection form / feedback panel now remember position and size across launches (frame autosave was missing on the underlying `NSWindow`/`NSPanel`)
- Saved connection passwords no longer disappear after relaunch. The legacy-keychain migration was deleting the only copy on sandboxed macOS; removed entirely
- Cmd+Z after editing a cell now clears the yellow "modified" highlight (the coordinator's `dataTabDelegate` was being nilled too eagerly)
- Tab switching: rapid Cmd+Number no longer leaves a tail of tab transitions after key release. AppKit switches now apply synchronously via `NSAnimationContext` with `duration = 0`
- Oracle: TIMESTAMP variants, INTERVAL DAY TO SECOND, INTERVAL YEAR TO MONTH, DATE, RAW, and BLOB render through typed decoders. INTERVAL YEAR TO MONTH and BFILE no longer crash on row fetch. Unknown types show `<unsupported: type>` instead of crashing (#965)
- Oracle: 23ai cloud and container handshakes no longer fail with `uncleanShutdown`. OOB urgent-byte send now requires `TNS_ACCEPT_FLAG_CHECK_OOB` advertisement (#483)
- Plugin install prompt reopens when connecting to a downloadable database type whose plugin is disabled or uninstalled (#975)
- Redshift: schema switcher no longer empty for non-admin users. Reads from `pg_namespace` filtered by `has_schema_privilege` instead of `information_schema.schemata` (#971)
- MCP: GET `/mcp` opens a real SSE notification stream
- MCP: concurrent tool calls no longer serialize at the dispatcher loop
- MCP: server validates `protocolVersion` and `MCP-Protocol-Version`; rejects unknown versions with `-32600 invalid_request`
- MCP: 429 responses include a real `Retry-After` header from the rate-limiter lockout
- MCP: token revocation cancels in-flight requests and terminates sessions
- MCP: CORS reflects the request `Origin` against an allowlist (`localhost`, `127.0.0.1`, `claude.ai`, `app.cursor.com`)
- MCP: stale `Mcp-Session-Id` after idle timeout returns JSON-RPC `-32001 "Session not found"` with HTTP 404, letting clients re-initialize cleanly instead of hanging until a 4-minute client timeout
- MCP: stdio bridge uses `FileHandle.bytes` AsyncBytes (no more silent exit on briefly empty stdin)
- MCP: SSE responses stream incrementally instead of buffering
- MCP: rate limiter keys on `(client_address, principal_fingerprint)` to close localhost auth-DoS
- MCP: in-app setup snippets use the stdio command form for `tablepro-mcp` (Claude Desktop rejected the URL form)
- MCP: duplicate `initialize` returns `invalid_request` instead of overwriting `clientInfo`
- MCP: `xcodebuild test` no longer leaves an orphan `TablePro.app` running
- MCP: server start cleans stale handshake file from a crashed previous PID
- MCP: activity log auto-refreshes when new audit entries are written

## [0.37.0] - 2026-05-01

### Added

- External API for Raycast, Cursor, Claude Desktop, and other MCP clients. New Integrations panel with token-based pairing (PKCE), per-connection access control, and a 90-day activity log
- New MCP tools: `list_recent_tabs`, `search_query_history`, `open_connection_window`, `open_table_tab`, `focus_query_tab`
- Per-connection External Access setting (`blocked` / `readOnly` / `readWrite`); effective scope is the minimum of token scope and connection level
- PostgreSQL ICU collation provider in Create Database (PG 15+)
- Connection URL parsing supports SSH `user:password@host`, multi-host, MongoDB auth params, and Redis database index
- SSH Private Key auth auto-resolves keys from `~/.ssh/config` and default locations (`id_ed25519`, `id_rsa`, `id_ecdsa`)
- Single-click cell editing in the data grid (no more double-click)
- Multi-cell paste from TSV clipboard data, grouped as one undo
- Shift+Tab navigates to the previous cell
- Copy rows in TSV, HTML table, and plain text for richer paste in spreadsheet apps
- AI provider settings allow manually entering a model name when the provider does not return one
- VoiceOver: column headers announce sort direction and priority; cells expose row and column index ranges

### Changed

- Result safety cap is enforced after the query runs, not by rewriting your SQL. When a result is capped, the status bar shows "Showing N rows (truncated)" with a Fetch All button. Load More on user-query tabs is removed; table-tab pagination is unchanged
- MCP server lazy-starts on first external request; manual enable is gone
- Settings tab renamed from "MCP" to "Integrations" with sections for connected clients, activity log, and pairing
- Activity log gained an Export button that writes the current filtered list to CSV
- Connection Advanced settings: AI Policy and External Clients share a single External Access section with a segmented control
- Create Database is driver-driven; engines without creation support hide the Create button instead of failing on click
- Data grid: persistent column reuse pool, SF Symbol sort indicators that respect light and dark mode, header divider taps trigger resize instead of sort, focus ring follows system accent
- Data grid undo/redo uses the window's UndoManager, unifying Cmd+Z across editor and grid
- Right-click during cell editing shows the native text context menu instead of the row menu
- OpenSSL shared as dylib across app and plugins, reducing bundle size by ~15MB

### Removed (BREAKING)

- Old name-based deep links (`tablepro://connect/{name}/...`) are gone. Use UUID-keyed paths from "Copy Connection Deep Link" in the sidebar context menu; saved bookmarks must be regenerated
- MCP server data directory moved from `~/Library/Application Support/com.TablePro/` to `~/Library/Application Support/TablePro/`. Re-pair external clients after upgrading. Delete the old directory with `rm -rf ~/Library/Application\ Support/com.TablePro`
- Separately distributed plugins (Oracle, DuckDB, MSSQL, MongoDB, BigQuery, LibSQL, Cassandra, Etcd, Cloudflare D1, DynamoDB) require update before use. PluginKit ABI bumped to 9
- Settings renamed: `enforceQueryResultLimit` is now `truncateQueryResults`, `queryResultLimit` is now `queryResultRowCap`. Custom values revert to defaults on first launch

### Fixed

- SELECT queries with a user-written LIMIT now return the requested row count. The query engine no longer strips your LIMIT and substitutes its own cap, so `LIMIT 10` returns 10 rows. Affected SQLite, DuckDB, LibSQL, ClickHouse, Redshift, Cloudflare D1, and the MCP query path. MSSQL and Oracle no longer silently inject `ORDER BY 1` either (#956)
- Crash on macOS 26 when opening SQL Preview
- File associations for `.sql`, `.sqlite`, `.duckdb` now appear in Finder's Open With menu
- New tab from the empty state replaces the placeholder instead of opening a side-by-side tab
- PostgreSQL Create Database collation errors on glibc-initialized servers (#927)
- Redshift Create Database emits valid `COLLATE { CASE_SENSITIVE | CASE_INSENSITIVE }` instead of PostgreSQL `LC_COLLATE` syntax
- SSH agent and `IdentityAgent` socket paths now expand `~` so 1Password and similar agents work
- Connection form `usePrivateKey=true` from URL no longer disables Test and Create buttons
- Transient connections from URL clean up keychain entries on connection failure
- Native Search Field focus regression when clearing text
- Group and connection deletions persist before firing the sync notification, fixing a race that could re-upload deleted records to iCloud
- MCP `execute_query`: trailing semicolons no longer break appended LIMIT/OFFSET
- Pairing approval: 5-minute countdown timer, searchable connection list, can no longer grant via Return key, requires explicit Approve click
- Token deletion and client disconnect now require confirmation
- Activity log: searchable across action, token, connection, and details; connection name shown instead of UUID prefix; single scroll owner
- Token, audit, and pairing sheets respect Dynamic Type and dark mode; warning banner stays visible in dark mode
- Token list switched to a native list with keyboard navigation, multi-select, and a context menu (Revoke, Copy ID, Delete)
- "Last used" timestamps use RelativeDateTimeFormatter for correct localization
- Refuse to generate SQL when the database dialect cannot be resolved, instead of silently emitting unquoted identifiers

## [0.36.0] - 2026-04-27

### Added

- GitHub Copilot: inline suggestions, chat, OAuth sign-in, schema context
- Query parameters: `:name` placeholders in SQL with inline value panel and native prepared statement binding
- Plugin auto-update at launch and one-click update in Settings
- Connection sharing: Copy Connection String, Copy TablePro Link, Copy as JSON via Share menu
- MCP server: token auth with permission tiers, TLS, remote access, rate limiting, stdio bridge, one-click setup for Claude Code/Desktop/Cursor
- Edit > Find menu item (Cmd+F)

### Changed

- AI settings rewritten as single tab with one active provider, per-provider config sheets
- Filter value field uses native SwiftUI suggestion dropdown
- MCP bridge pins TLS certificate fingerprint
- Native NSSearchField in keyboard shortcuts, database switcher, quick switcher
- About window uses standard macOS panel

### Fixed

- Plugin ABI mismatch guard for user-installed plugins
- SQL parameter escaping for control characters and edge-case formats
- Query parameter conversion for Bool, Date, Data, non-finite numbers
- Filter preset duplicate name overwrite
- Raw SQL filter injection and destructive statement validation
- IME input (Chinese, Japanese, Korean) in filter value field
- MCP server shutdown on app quit and access policy enforcement
- Foreign app import: SSL/SSH parsing for TablePlus, DBeaver, Sequel Ace
- Export race condition, missing confirmation dialog, empty state
- Window position restore, connection error display, list selection clicks
- Localization for error messages, connection labels, filter options

## [0.35.0] - 2026-04-25

### Added

- MongoDB multi-host connections for replica sets
- JSON results view mode with Data/Structure/JSON toggle in status bar
- JSON viewer: "Open in Window" action for resizing and fullscreen
- Import URL: dynamic placeholder, parsed preview, clipboard auto-paste, libSQL/D1/Oracle/ClickHouse/etcd support
- In-app feedback form via Help > Report an Issue
- Per-connection "Local only" option to exclude from iCloud sync
- Filter operator picker shows SQL symbols alongside names
- SQL autocomplete suggests columns before FROM using cached schema
- MCP query safety: server-side confirmation for write and destructive queries

### Changed

- Native macOS UI: menu pickers, native alerts, native List selection, NSSearchField, borderless toolbar buttons
- Quit dialog defaults to Cancel on Return key
- Connection form delete button moved to far left

### Fixed

- Connection form overflow with SSH jump hosts and TOTP fields
- Missing confirmation on group deletion
- Plugin principalClass resolved off main thread
- Crash when scrolling AI Chat during streaming on macOS 15.x
- Connection failure on PostgreSQL-compatible databases without `SET statement_timeout`
- Schema-qualified table names resolve correctly in autocomplete
- Alert dialogs use sheet attachment instead of bare modal

## [0.34.0] - 2026-04-22

### Added

- libSQL / Turso plugin
- JSON viewer with text/tree toggle
- MCP server with client list and status menu
- Import connections from TablePlus, Sequel Ace, DBeaver
- Database CLI terminal (`Ctrl+Cmd+\``)
- Structure tab: alter columns, indexes, foreign keys, primary keys

### Fixed

- SQL formatter preserving original case, UNION and parentheses spacing

### Changed

- Sidebar toggle uses Xcode-style navigator buttons
- Sidebar and inspector use native split view controls
- Theme colors follow system appearance and accent color. Removed Layout tab, font sizes use system text styles.

## [0.33.0] - 2026-04-19

### Added

- Cancel running query from toolbar or `Cmd+.`
- Execute All Statements shortcut (Cmd+Shift+Enter) (#770)
- Drop database from the database switcher (context menu, toolbar button, Delete key)
- Query result limit setting in Data Grid preferences
- Structure tab: search, sort, count badges, PK column, DDL view with highlighting, Copy As (CSV/JSON/SQL), dropdown pickers, destructive change confirmation
- Structure tab: charset/collation (MySQL), index prefix length, partial indexes (PostgreSQL), cross-schema FK, schema changes in query history
- ClickHouse: parts tab actions (optimize table, drop/detach partition)
- Streaming export for query results with partial loading (no memory limit)
- Import error handling modes: Stop and Rollback, Stop and Commit, Skip and Continue
- Handoff via NSUserActivity

### Changed

- Query tabs load rows progressively (default 10,000) with Load More and Fetch All in status bar
- Main editor window rewritten on AppKit (`NSWindowController` + `NSToolbar`) for faster tab opens and correct lifecycle
- Toolbar layout follows Apple HIG (sidebar left, connection center, view actions right)
- Export engine rewritten: streaming row fetch, macOS system progress, atomic file writes
- SQL import parser rewritten: DELIMITER support, MySQL conditional/hash comments, chunk boundary handling, single-pass async decompression, error surfacing

### Fixed

- Selection highlight not covering the last line on Cmd+A (#770)
- Cmd+W closing the connection window instead of clearing to empty state
- ER Diagram and Server Dashboard replacing the current tab instead of opening a new one
- Welcome window stealing focus on connect, disabling Cmd+T until manual click
- Toolbar empty on second tab, menu shortcuts disabled after toolbar click
- AI chat freeze when large queries or results are in the system prompt (#774)
- AI chat panel not updating when switching database connections
- Schema restored on reconnect for PostgreSQL, Redshift, and BigQuery (#777)
- Database restored after auto-reconnect (was lost when connection dropped)
- Database switch no longer closes windows before confirming success
- Redis database selection persisted across sessions
- SSH jumphost lost after disconnect or app restart (#790)
- Password appears missing when Keychain is locked after reboot (#780)
- Import: correct rollback reporting, FK checks restored after failure, decompressed-size progress
- JSON export no longer coerces leading-zero strings to integers
- XLSX export auto-splits tables exceeding 1,048,576 rows into multiple sheets
- CSV formula injection guard corrected to OWASP-standard prefixes only
- MQL export validates JSON values before passthrough
- SQL export gzip compression is now async and cancellable
- Export progress bar reliably reaches 100%

## [0.32.1] - 2026-04-17

### Changed

- Revert in-app tab bar refactor to restore native macOS window tabs (stability)

## [0.32.0] - 2026-04-16

### Fixed

- Raw SQL injection via external URL scheme deeplinks — now requires user confirmation
- MySQL prepared statements silently truncating columns larger than 64KB
- MSSQL error messages misattributed when multiple connections open simultaneously
- BigQuery filter injection via unescaped column names and unvalidated operators
- App quitting without warning when tabs have unsaved edits
- Connection list corruption risk from non-atomic UserDefaults writes
- Stale user-installed plugins silently rejected with no UI feedback
- SSL mode picker showing misleading "Required" instead of "Required (skip verify)"
- Plugin load blocking main thread on first connection after launch

### Changed

- OpenSSL updated to 3.4.3 (CVE-2025-9230, CVE-2025-9231)
- SHA-256 checksum verification added to FreeTDS, Cassandra, and DuckDB build scripts
- Memory pressure monitoring now reactive via DispatchSource

## [0.31.5] - 2026-04-14

### Fixed

- Fix AI chat hanging the app during streaming, schema fetch, and conversation loading (#735)
- SSH Agent auth: fall back to key file from `~/.ssh/config` or default paths when agent has no loaded identities (#729)
- Wire AI Explain (⌘L), Optimize (⌘⌥L), and Toggle Sidebar (⌘0) shortcuts to menu bar commands
- Keyboard shortcuts follow macOS HIG — remap Quick Switcher to ⌘⇧O, Format Query to ⌘⇧L, fix stale tooltip hints
- SSH-tunneled connections failing to reconnect after idle/sleep — health monitor now rebuilds the tunnel, OS-level TCP keepalive detects dead NAT mappings, and wake-from-sleep triggers immediate validation (#736)
- Composite primary key tables: editing or deleting a row affects all rows sharing the first PK value instead of just the target row
- Structure view saves bypass safe mode on read-only connections

## [0.31.4] - 2026-04-14

### Added

- iOS: database brand icons instead of SF Symbols (#733)

### Fixed

- Native tab bar "+" button always creates "Query 1" instead of incrementing (#727)
- Sidebar gap inconsistent when switching tabs (#728)
- SSH Agent auth failing when SSH_AUTH_SOCK not in process env (#729)
- iOS: SSH private key import file not working during test connection (#730)
- iOS: SQLite file picker not updating after file selection (#732)
- Default shortcut mismatch with toast in toggle inspector (#726)

## [0.31.3] - 2026-04-13

### Added

- Restore all open connections and tabs after quitting the app (#703)

### Fixed

- Database Switcher: auto-select first item on fast typing (#714)
- AI settings: fix Ollama model selection and error messages (#712)
- SQL formatter: rewrite with token-based architecture (#705)
- Filters: `= NULL` auto-converts to `IS NULL`, BETWEEN and IN/NOT IN NULL handling (#706)
- SQLite: auto-detect schema changes from external tools (#704)
- UI layout stability when toggling menus, panels, and inspectors (#702)
- Misc bug fixes: save tabs before DB switch, log rollback failures, standardize colors, fix localization, button safety, filter validation (#707)
- Fix Ollama AI chat streaming — responses were silently discarded due to wrong stream format parsing

### Changed

- Keyboard shortcuts follow macOS HIG — `⌘F` is Find, `⌘⇧F` for filters, `⌘⌥I` for inspector, `⌘0` for sidebar
- Format Query and Pagination shortcuts now customizable in Settings
- Menu bar restructured per macOS HIG: ⌘N opens connection list (#722), new Query menu, Help search restored, duplicate items removed

## [0.31.2] - 2026-04-13

### Fixed

- Query tabs always named "Query 1" instead of incrementing (#695)
- Sidebar empty in new or restored window tabs (#694)
- Tab titles, order, and persistence lost on quit/restore
- PostgreSQL version display for v10+ (#698)
- License activation metadata and deactivation error handling

## [0.31.1] - 2026-04-12

### Fixed

- iCloud Sync not working on TestFlight/App Store builds (CloudKit environment set to Production)

## [0.31.0] - 2026-04-12

### Added

- Server Dashboard: active sessions, metrics, slow queries (PostgreSQL, MySQL, MSSQL, ClickHouse, DuckDB, SQLite)
- Handoff support between iOS and macOS
- iOS: full-text search in data browser, state restoration, iPad keyboard shortcuts

### Changed

- Sidebar table loading refactored: single source of truth, explicit loading states, no race conditions on database switch

### Fixed

- Create Database dialog now shows correct options per database type (encoding/LC_COLLATE for PostgreSQL, hidden for Redis/etcd)
- SSH tunnel with `~/.ssh/config` profiles (#672): `Include` directives, token expansion, multi-word `Host` filtering

## [0.30.1] - 2026-04-10

### Added

- Auto-uppercase SQL keywords setting (#660)
- Unified cell editor chevrons for boolean, enum, date, JSON, blob columns (#665)

### Fixed

- MSSQL connection failing on Docker/fresh SQL Server (#661)
- Context menu Format SQL not working (#659)

## [0.30.0] - 2026-04-10

### Added

- ER diagram with interactive layout, crow's foot notation, and PNG export (#186)
- Space key toggles FK preview popover (#648)
- Connection drag-to-reorder in iOS app with iCloud sync (#652)

### Fixed

- Fix export dialog doing nothing on macOS Tahoe due to incorrect window reference for save panel (#654)
- Fix column visibility popover and hex editor alignment — left-align per macOS HIG (#653)
- Accept SQLAlchemy-style connection URLs with driver hints (#642)

## [0.29.0] - 2026-04-09

### Added

- Maintenance tools via table context menu (VACUUM, ANALYZE, OPTIMIZE, REINDEX, CHECK TABLE, etc.)
- EXPLAIN plan visualization with diagram, tree, and raw views (PostgreSQL, MySQL)

### Fixed

- Fix cross-schema foreign key preview, edit, and navigation for PostgreSQL and MySQL (#644)
- Fix macOS HIG compliance: system colors, accessibility labels, theme tokens, localization
- Fix idle ping spin loop caused by exhausted AsyncStream iterator (#618)
- Skip exact row count for large tables — use database statistics estimate (#519)

### Changed

- Theme font pickers now list installed monospaced fonts dynamically instead of a fixed built-in list

## [0.28.0] - 2026-04-07

### Added

- Smart value detection for UUIDs in BINARY(16) and timestamps in integer columns
- Per-column "Display As" override via column header context menu
- iOS: safe mode, FK navigation, syntax highlighting

### Fixed

- Fix excessive idle ping traffic from orphaned monitor tasks
- Fix Cmd+W save not persisting data grid changes
- Fix window sizing, selection highlight, and connection switcher errors
- Move file loading off main thread, replace timing hacks with signals

## [0.27.5] - 2026-04-06

### Added

- iOS: groups, tags, filter, sort, pagination, query history, export to clipboard, Spotlight, Siri Shortcuts, Home Screen widget

### Fixed

- Fix crashes in SSH tunnel, export dialog, and jump host removal
- Fix data races in storage layers (MainActor isolation)
- Use native sheet presentation for all dialogs and file pickers
- Replace event monitors and timing hacks with native SwiftUI APIs

### Changed

- Migrate undo system to NSUndoManager

## [0.27.4] - 2026-04-05

### Added

- Cloudflare D1: batch query execution via REST API for multi-statement SQL
- Cloudflare D1: schema editing — CREATE TABLE, ADD/DROP COLUMN, CREATE/DROP INDEX

### Fixed

- Multi-statement SQL execution fails on Cloudflare D1, ClickHouse, and other drivers that don't support transactions

### Changed

- Use Apple-standard `xcodebuild archive` + `exportArchive` build pipeline with dSYM collection

## [0.27.3] - 2026-04-03

### Added

- Structure tab context menu with Copy Name, Copy Definition (SQL), Duplicate, and Delete for columns, indexes, and foreign keys
- Foreign key preview: press Cmd+Enter on a FK cell to see the referenced row in a popover
- Column header: sort ascending/descending and show all hidden columns in context menu
- Data grid: preview and navigate FK references from right-click context menu
- Data grid: add row from right-click on empty space

### Fixed

- Oracle: crash when opening views caused by OracleNIO state-machine corruption from concurrent queries, LONG column types, and DBMS_METADATA errors

## [0.27.2] - 2026-04-02

### Added

- Option to group all connection tabs in one window instead of separate windows per connection

### Changed

- Separate preferred themes for Light and Dark appearance modes, with automatic switching in Auto mode

## [0.27.1] - 2026-04-01

### Fixed

- Table queries incorrectly prefixed with connection username as schema name on non-schema databases (MySQL, MariaDB, ClickHouse, Redis, etc.), causing "Table 'username.table' doesn't exist" errors when opening a second table tab

## [0.27.0] - 2026-03-31

### Added

- Option to prompt for database password on every connection instead of saving to Keychain
- Autocompletion for filter fields: column names and SQL keywords suggested as you type (Raw SQL and Value fields)
- Multi-line support for Raw SQL filter field (Option+Enter for newline)
- Visual Create Table UI with multi-database support (sidebar → "Create New Table...")
- Auto-fit column width: double-click column divider or right-click → "Size to Fit"
- Collapsible results panel (`Cmd+Opt+R`), multiple result tabs for multi-statement queries, result pinning
- Inline error banner for query errors
- JSON syntax highlighting and brace matching in Details sidebar and JSON editor popover
- Database-aware SQL functions in field menu (MySQL, PostgreSQL, SQLite, SQL Server, ClickHouse)

### Changed

- Replace GCD dispatch patterns with Swift structured concurrency
- Refactor Details sidebar into modular field editor architecture with extracted editor components

### Fixed

- PostgreSQL: Schema name lost after app restart, causing "relation does not exist" errors for non-public schemas
- Error dialog OK button not dismissing when a SwiftUI sheet is active, making the app unusable
- SQL Server: Unicode characters (Thai, CJK, etc.) in nvarchar/nchar/ntext columns displaying as question marks
- Globe+F (fn+F) fullscreen shortcut not working in SwiftUI lifecycle app

## [0.26.0] - 2026-03-29

### Added

- Global toggle to disable all AI features (Settings > AI)
- Drag to reorder columns in the Structure tab (MySQL/MariaDB)
- Nested hierarchical groups for connection list (up to 3 levels deep)
- Confirmation dialogs for deep link queries, connection imports, and pre-connect scripts
- JSON fields in Row Details sidebar now display in a scrollable monospaced text area
- Open, save, and save-as for SQL files with native macOS title bar integration (#475)
- BigQuery plugin support (Google BigQuery analytics via REST API)

### Changed

- Removed query history sync from iCloud Sync (connections, groups, settings, and SSH profiles still sync)

### Fixed

- SQL editor not auto-focused on new tab and cursor missing after tab switch
- Long lines not scrollable horizontally in the SQL editor
- Home and End keys not moving cursor in the SQL editor (#448)
- SSH profile lost after app restart when iCloud Sync enabled
- MariaDB JSON columns showing as hex dumps instead of JSON text
- MongoDB Atlas TLS certificate verification failure
- ENUM/SET dropdown chevron buttons not showing on first table open

## [0.25.0] - 2026-03-27

### Added

- Connection sharing: export/import connections as `.tablepro` files with import preview and duplicate detection (#466)
- Encrypted export with credentials, protected by AES-256-GCM passphrase (Pro)
- Linked Folders: watch a shared directory for `.tablepro` files (Pro)
- Environment variable references (`$VAR`, `${VAR}`) in connection fields (Pro)

## [0.24.2] - 2026-03-26

### Fixed

- XLSX export producing corrupted files that Excel cannot open (#464)
- Deep link cold launch missing toolbar and duplicate windows (#465)

### Added

- Enum/set picker support for PostgreSQL custom enums, ClickHouse Enum8/Enum16, and DuckDB ENUM types
- Boolean picker for MSSQL BIT columns and MySQL TINYINT(1) convention
- Correct type classification for ClickHouse Nullable()/LowCardinality() wrappers, MSSQL MONEY/IMAGE/DATETIME2, DuckDB unsigned integers, and parameterized MySQL integer types

## [0.24.1] - 2026-03-26

### Fixed

- Keyboard shortcut hints in welcome window footer overflowing and truncating when too many items are displayed

## [0.24.0] - 2026-03-26

### Added

- Multi-select connections in Welcome window (Cmd+Click, Shift+Click) with bulk delete (⌘⌫), Move to Group, and multi-connect
- Reorder connections within groups and reorder groups in Welcome window
- ClickHouse, MSSQL, Redis, XLSX Export, MQL Export, and SQL Import now ship as built-in plugins
- Large document safety caps for syntax highlighting (skip >5MB, throttle >50KB)
- Lazy-load full values for LONGTEXT/MEDIUMTEXT/CLOB columns in the detail pane sidebar

### Fixed

- SSH profile connections displaying incorrect host/username on the Welcome window home screen (#454)
- Saved connections disappearing after normal app quit (Cmd+Q) while persisting after force quit (#452)
- Crash when disconnecting an etcd connection while requests are in-flight
- Detail pane showing truncated values for LONGTEXT/MEDIUMTEXT/CLOB columns, preventing correct editing
- Redis hash/list/set/zset/stream views showing empty or misaligned rows when values contained binary, null, or integer types

## [0.23.2] - 2026-03-24

### Fixed

- MongoDB Atlas connections failing to authenticate (#438)
- MongoDB TLS certificate verification skipped for SRV connections
- Active tab data no longer refreshes when switching back to the app window
- Undo history preserved when switching between database tables
- Health monitor now detects stuck queries beyond the configured timeout
- SSH tunnel closure errors now logged instead of silently discarded
- Schema/database restore errors during reconnect now logged
- Memory not released after closing tabs
- New tabs opening as separate windows instead of joining the connection tab group
- Clicking tables in sidebar not opening table tabs

## [0.23.1] - 2026-03-24

### Added

- Test Connection button in SSH profile editor to validate SSH connectivity independently

### Changed

- Improve performance: faster sorting, lower memory usage, adaptive tab eviction

## [0.23.0] - 2026-03-22

### Added

- Redis key namespace tree view with collapse/expand grouping in sidebar (#418)
- Keyboard focus navigation (Tab, Ctrl+J/K/N/P, arrow keys) for connection list, quick switcher, and database switcher
- MongoDB `mongodb+srv://` URI support with SRV toggle, Auth Mechanism dropdown, and Replica Set field (#419)
- Show all available database types in connection form with install status badge (#418)

### Changed

- MongoDB `authSource` defaults to database name per MongoDB URI spec instead of always "admin"

### Fixed

- DuckDB: TIMESTAMPTZ, TIMETZ, and other temporal columns displaying as null (#424)
- Onboarding "Get Started" button not rendering on macOS 15 until window loses focus (#420)
- MongoDB collection loading uses `estimatedDocumentCount` and smaller schema sample for faster sidebar population

## [0.22.1] - 2026-03-22

### Added

- Show/hide row numbers column in data grid (Settings > Data Grid)
- Persist column widths and order per table across tab switches, view toggles, and app restarts

### Fixed

- Show correct version for installed registry plugins (#410)
- Dangling pointer in release builds due to incorrect withUnsafeBufferPointer usage
- AI provider connection test error handling (#407)
- Use-after-free crash in Redis plugin redisFree

## [0.22.0] - 2026-03-21

### Added

- Export query results directly to CSV, JSON, SQL, XLSX, or MQL via File menu, context menu, or toolbar
- Pro license gating for Safe Mode (Touch ID) and XLSX export
- License activation dialog

- Reusable SSH tunnel profiles: save SSH configurations once and select them across multiple connections
- Ctrl+HJKL navigation as arrow key alternative for keyboards without dedicated arrow keys
- Amazon DynamoDB database support with PartiQL queries, AWS IAM/Profile/SSO authentication, GSI/LSI browsing, table scanning, capacity display, and DynamoDB Local support

### Fixed

- High CPU usage (79%+) and energy consumption when idle (#394)
- etcd connection failing with 404 when gRPC gateway uses a different API prefix (auto-detects `/v3/`, `/v3beta/`, `/v3alpha/`)
- Data grid editing (delete rows, modify cells, add rows) not working in query tabs (#383)

## [0.21.0] - 2026-03-19

### Added

- Cloudflare D1 database support
- Match highlighting in autocomplete suggestions (matched characters shown in bold)
- Loading spinner in autocomplete popup while fetching column metadata

### Changed

- Refactored autocomplete popup to native SwiftUI (visible selection highlight, native accent color, scroll-to-selection)
- Autocomplete now suppresses noisy empty-prefix suggestions in non-browseable contexts (e.g., after SELECT, WHERE)
- Autocomplete ranking stays consistent as you type (unified fuzzy scoring between initial display and live filtering)
- Increased autocomplete suggestion limit from 20 to 40 for schema-heavy contexts (FROM, SELECT, WHERE)

## [0.20.4] - 2026-03-19

### Fixed

- SQL syntax error when editing columns with reserved keyword names (e.g., `database`, `table`, `order`) in MySQL/PostgreSQL/SQLite
- High CPU usage and memory leaks at idle
- N+1 query performance in foreign key fetching with bulk queries
- Architecture-specific update delivery using `sparkle:hardwareRequirements`

### Changed

- Improved performance for medium and low severity bottlenecks (query history, tab persistence, sidebar rendering)

## [0.20.3] - 2026-03-18

### Added

- Optional iCloud Keychain sync for connection passwords

### Fixed

- `Use ~/.pgpass` setting not persisting when saving a PostgreSQL connection

## [0.20.2] - 2026-03-18

### Fixed

- Safe mode badge not displaying for silent level
- Safe mode level reading from immutable connection state instead of live toolbar state
- `~/.pgpass` password lookup using SSH tunnel host instead of original host when connecting through SSH

## [0.20.1] - 2026-03-17

### Fixed

- Plugin registry compatibility with PluginKit version 2

## [0.20.0] - 2026-03-17

### Added

- Turkish language in Settings > General (Türkçe) with Turkish translations for UI strings
- etcd v3 plugin with prefix-tree key browsing, etcdctl syntax editor, lease management, watch, mTLS, auth, and cluster info
- Save Changes button in toolbar for committing pending data edits
- Confirmation dialog before deleting a connection
- Confirmation dialog before sort, pagination, filter, or search discards unsaved edits

### Fixed

- SSH tunnel crashes caused by concurrent libssh2 calls on the same session
- Unsaved cell edits lost when switching tabs, sorting, paginating, filtering, or switching apps
- Auto-reconnect and health monitor silently discarding unsaved changes
- SSH tunnel recovery failing after tunnel death due to stale driver state
- Health monitor ping interfering with active user queries
- Connection test not cleaning up SSH tunnel on completion
- Test connection success indicator not resetting after field changes
- SSH port field accepting invalid values
- DROP TABLE and TRUNCATE TABLE sidebar operations producing no SQL for plugin-based drivers
- Foreign key navigation arrows not appearing after switching databases with Cmd+K on MySQL
- Sidebar not refreshing after creating or dropping tables
- Dropping a table disconnecting the database when the dropped table's tab was active

## [0.19.1] - 2026-03-16

### Fixed

- SSH tunnel connections timing out due to relay deadlock
- Plugin metadata dispatch failing for externally installed plugins
- SSH public key authentication error messages now include detailed failure reason

## [0.19.0] - 2026-03-15

### Added

- iCloud Sync (Pro): sync connections, groups, tags, settings, and query history across Macs with per-category toggles, conflict resolution, and real-time status indicator
- SQL Favorites: save frequently used queries with optional keyword bindings for autocomplete expansion
- Copy selected rows as JSON from context menu and Edit menu
- Help menu and welcome screen links to website, documentation, GitHub, and sponsor page
- Display BLOB data as hex dump in detail view sidebar

### Fixed

- SSH agent connections failing when socket path contains `~` (e.g., 1Password agent)
- Keychain authorization prompt no longer appears on every table open

## [0.18.1] - 2026-03-14

### Fixed

- Plugin download counts now accumulate across all versions instead of only counting the current release

## [0.18.0] - 2026-03-14

### Added

- Theme engine: 4 built-in themes (Default Light/Dark, Dracula, Nord), custom themes with full color/font/layout customization, import/export as JSON
- Theme registry: browse, install, and update community themes from the plugin registry
- App-level appearance mode: Light, Dark, or Auto (follow system), independent of theme
- Cassandra and ScyllaDB database support (downloadable plugin)
- SSH TOTP/two-factor authentication with auto-generate and prompt modes
- SSH host key verification with fingerprint confirmation
- Keyboard Interactive SSH authentication
- Column visibility: toggle columns on/off via status bar or header context menu
- Copy as INSERT/UPDATE SQL from data grid context menu
- `~/.pgpass` support for PostgreSQL/Redshift connections
- Pre-connect script: run a shell command before each connection
- MSSQL query cancellation and lock timeout support
- Custom plugin registry URL for enterprise/private registries

### Changed

- Extracted MSSQL, MongoDB, Redis, XLSX export, MQL export, and SQL import into downloadable plugins. MySQL, PostgreSQL, SQLite, CSV, JSON, and SQL export remain built-in
- Redesigned Plugins settings with master-detail layout and download counts
- All database-specific behavior now driven by plugin metadata instead of hardcoded switches, enabling third-party database plugins
- Connection form fields, sidebar labels, and SQL dialect features are now fully plugin-driven

### Fixed

- Plugin icon rendering now supports custom asset images alongside SF Symbols

## [0.17.0] - 2026-03-11

### Added

- DuckDB database support — connect to `.duckdb` files, query CSV/Parquet/JSON files via SQL, schema navigation, and DuckDB extension management
- MongoDB configurable auth database (`authSource`) — authenticate against any database instead of hardcoded `admin`

### Fixed

- MongoDB Read Preference, Write Concern, and Redis Database not persisted across app restarts

- Result truncation at 100K rows now reported to UI via `PluginQueryResult.isTruncated` instead of being silently discarded
- DELETE and UPDATE queries using all columns in WHERE clause instead of just the primary key for PostgreSQL, Redshift, MSSQL, and ClickHouse
- SSL/TLS always being enabled for MongoDB, Redis, and ClickHouse connections due to case mismatch in SSL mode string comparison (#249)
- Redis sidebar click showing data briefly then going empty due to double-navigation race condition (#251)
- MongoDB showing "Invalid database name: ''" when connecting without a database name

### Changed

- Namespaced `disabledPlugins` UserDefaults key to `com.TablePro.disabledPlugins` with automatic migration
- Removed unused plugin capability types (sqlDialect, aiProvider, cellRenderer, sidebarPanel)
- SQLite driver extracted from built-in bundle to downloadable plugin, reducing app size
- Unified error formatting across all database drivers via default `PluginDriverError.errorDescription`, removing 10 per-driver implementations
- Standardized async bridging: 5 queue-based drivers (MySQL, PostgreSQL, MongoDB, Redis, MSSQL) now use shared `pluginDispatchAsync` helper
- Added localization to remaining driver error messages (MySQL, PostgreSQL, ClickHouse, Oracle, Redis, MongoDB)
- NoSQL query building moved from Core to MongoDB/Redis plugins via optional `PluginDatabaseDriver` protocol methods
- Standardized parameter binding across all database drivers with improved default escaping (type-aware numeric handling, NUL byte stripping, NULL literal support)

### Added

- Open SQLite database files directly from Finder by double-clicking `.sqlite`, `.sqlite3`, `.db3`, `.s3db`, `.sl3`, and `.sqlitedb` files (#262)
- Export plugin options (CSV, XLSX, JSON, SQL, MQL) now persist across app restarts
- Plugins can declare settings views rendered in Settings > Plugins
- True prepared statements for MSSQL (`sp_executesql`) and ClickHouse (HTTP query parameters), eliminating string interpolation for parameterized queries
- Batch query operations for MSSQL, Oracle, and ClickHouse, eliminating N+1 query patterns for column, foreign key, and database metadata fetching; SQLite adds a batched `fetchAllForeignKeys` override within PRAGMA limitations
- `PluginDriverError` protocol in TableProPluginKit for structured error reporting from driver plugins, with richer connection error messages showing error codes and SQL states
- `pluginDispatchAsync` concurrency helper in TableProPluginKit for standardized async bridging in plugins
- Shared `PluginRowLimits` constant in TableProPluginKit with 100K row default, enforced across all 8 driver plugins (ClickHouse, MSSQL, Oracle previously had no cap)
- `driverVariant(for:)` method on `DriverPlugin` protocol for dynamic multi-type plugin dispatch, replacing hardcoded variant mapping
- Safe mode levels: per-connection setting with 6 levels (Silent, Alert, Alert Full, Safe Mode, Safe Mode Full, Read-Only) replacing the boolean read-only toggle, with confirmation dialogs and Touch ID/password authentication for stricter levels
- Preview tabs: single-click opens a temporary preview tab, double-click or editing promotes it to a permanent tab
- Import plugin system: SQL import extracted into a `.tableplugin` bundle, matching the export plugin architecture
- `ImportFormatPlugin` protocol in TableProPluginKit for building custom import format plugins
- SQLImportPlugin as the first import format plugin (SQL files and .gz compressed SQL)
- Oracle and ClickHouse shipped as downloadable plugins, reducing app bundle size for most users
- Plugin install prompt when connecting to a database whose driver plugin is not installed
- `databaseTypeIds` field on registry plugins for mapping registry entries to database types
- `build-plugin.sh` script and `build-plugin.yml` CI workflow for building standalone plugin releases

## [0.16.1] - 2026-03-09

### Fixed

- Stale filter causing repeated errors when restoring tabs after schema/database switch (#237)
- Sidebar showing old tables during database/schema switch instead of loading state
- Sidebar search field disappearing when no tables match filter on macOS 15 and earlier (#235)
- Disabled plugin database types still appearing in connection form picker
- Main window not closing before reopening welcome screen on connection failure

## [0.16.0] - 2026-03-09

### Fixed

- Inspector separator no longer bleeds into toolbar area with default connection color (#228)
- Inspector toggle no longer lags due to synchronous UserDefaults writes during animation (#229)

### Added

- Direct `.tableplugin` bundle installation via file picker, Finder double-click, and drag-and-drop
- Plugin capability enforcement — registration now gated on declared capabilities, with validation warnings for mismatches
- Plugin dependency declarations — plugins can declare required dependencies via `TableProPlugin.dependencies`, validated at load time
- Plugin state change notification (`pluginStateDidChange`) posted when plugins are enabled/disabled
- Restart recommendation banner in Settings > Plugins after uninstalling a plugin
- Startup commands — run custom SQL after connecting (e.g., SET time_zone) in Connection > Advanced tab
- Plugin system architecture — all 8 database drivers (MySQL, PostgreSQL, SQLite, ClickHouse, MSSQL, MongoDB, Redis, Oracle) extracted into `.tableplugin` bundles loaded at runtime
- Export format plugins — all 5 export formats (CSV, JSON, SQL, XLSX, MQL) extracted into `.tableplugin` bundles with plugin-provided option views and per-table option columns
- Settings > Plugins tab for plugin management — list installed plugins, enable/disable, install from file, uninstall user plugins, view plugin details
- Plugin marketplace — browse, search, and install plugins from the GitHub-hosted registry with SHA-256 checksum verification, ETag caching, and offline fallback
- TableProPluginKit framework — shared protocols and types for driver and export plugins
- ClickHouse database support with query progress tracking, EXPLAIN variants, TLS/HTTPS, server-side cancellation, and Parts view

### Changed

- Reduce memory: eliminate dedicated ping driver (~30-50 MB per connection), use main driver for health checks
- Reduce memory: evict inactive native window-tab row data after 5s, re-fetch on focus
- Reduce memory: lazy-load plugin bundles on first use instead of at startup (~20-30 MB saved)
- Reduce memory: remove duplicate sourceQuery string from RowBuffer
- Reduce memory: InMemoryRowProvider references RowBuffer directly instead of copying rows (~3-10 MB per tab)
- Reduce memory: eliminate metadata driver entirely, multiplex all queries on main driver (~30-50 MB per connection)
- Reduce memory: lazy AIChatViewModel initialization (deferred until AI panel is first opened)
- Reduce memory: remove duplicate connections array from ContentView (use ConnectionStorage.shared directly)
- Reduce CPU: consolidate per-editor NSEvent monitors into shared EditorEventRouter singleton (O(n) → O(1) per event)
- Fix tab persistence: aggregate tabs from all windows at quit time instead of last-write-wins per-coordinator save
- Split DatabaseManager.sessionVersion into fine-grained connectionListVersion and connectionStatusVersion to reduce cascade re-renders
- Extract AppState property reads into local lets in view bodies for explicit granular observation tracking
- Reorganized project directory structure: Services, Utilities, Models split into domain-specific subdirectories
- Database driver code moved from monolithic app binary into independent plugin bundles under `Plugins/`

## [0.15.0] - 2026-03-08

### Added

- Oracle Database support via OCI (Oracle Call Interface)
- Add database URL scheme support — open connections directly from terminal with `open "mysql://user@host/db" -a TablePro` (supports MySQL, PostgreSQL, SQLite, MongoDB, Redis, MSSQL, Oracle)
- SSH Agent authentication method for SSH tunnels (compatible with 1Password SSH Agent, Secretive, ssh-agent)
- Multi-jump SSH support — chain multiple SSH hops (ProxyJump) to reach databases through bastion hosts

### Changed

- Replace CodeEditLanguages xcframework (38 grammars) with local package compiling only SQL, Bash, and JavaScript, reducing app binary size by ~55%

### Fixed

- Fix memory leak where session state objects were recreated on every tab open due to SwiftUI `@State` init trap, causing 785MB usage at 5 tabs with 734MB retained after closing
- Fix per-cell field editor allocation in DataGrid creating 180+ NSTextView instances instead of sharing one
- Fix NSEvent monitor not removed on all popover dismissal paths in connection switcher
- Fix race condition in FreeTDS `disconnect()` where `dbproc` was set to nil without holding the lock
- Fix data race in `MainContentCoordinator.deinit` reading `nonisolated(unsafe)` flags from arbitrary threads
- Fix JSON encoding and file I/O blocking the main thread in TabStateStorage
- Fix MySQL/MariaDB getting `BEGIN` instead of `START TRANSACTION` in table operations and SQL preview
- Fix port resetting to default value when editing a connection with a custom port
- Replace `.onTapGesture` with `Button` in color pickers, section headers, group headers, and connection switcher for VoiceOver accessibility
- Fix data race on `isAppTerminating` static var in `MainContentCoordinator` using `OSAllocatedUnfairLock`
- Fix `MainActor.assumeIsolated` crash risk in `VimKeyInterceptor` notification observer
- Fix data race on `conn` pointer in `LibPQConnection` during disconnect and cancel
- Fix SSH askpass script written with world-readable permissions; now uses atomic `0o700` creation and immediate cleanup
- Fix potential dict mutation during iteration in `DatabaseManager.disconnectAll()`
- Fix welcome screen showing blank panel when connections have orphaned group IDs
- Fix multiple tabs auto-executing queries simultaneously on connection restore, causing lag
- Fix welcome window becoming oversized after closing main windows due to AppKit scene restoration
- Fix unescaped identifiers in MySQL `SHOW CREATE TABLE`/`VIEW` queries allowing SQL injection via table names
- Fix `QueryResultRow` equality ignoring cell values, preventing SwiftUI from re-rendering updated rows
- Fix status bar row info text rendering off-center due to duplicate spacer
- Fix `Cmd+Delete` in sidebar search or right sidebar clearing the query editor
- Fix SSH tunnel processes not terminated when closing connection window or quitting the app

## [0.14.1] - 2026-03-06

### Added

- Add database and schema switching for PostgreSQL connections via ⌘K

## [0.14.0] - 2026-03-05

### Added

- Microsoft SQL Server (MSSQL) database support via FreeTDS
- Support for editing and deleting rows in tables without a primary key

### Fixed

- Fix MSSQL connection losing selected database after disconnect and reconnect when no default database is configured
- DELETE operations on tables without a primary key now show an error if row data is missing instead of being silently dropped
- SQLite and MSSQL now use safe single-row limits for DELETE and UPDATE on tables without a primary key
- Fix high CPU/RAM on app launch from blocking storage init, unsynchronized health monitors, and excessive retry loops
- Fix O(n log n) row cache eviction in RowProvider by replacing sorted eviction with O(n) distance-threshold filter
- Fix O(n) string operations in GeometryWKBParser, RedisDriver, and autocomplete scoring by switching to NSString O(1) indexing
- Fix slow database switcher loading by replacing N+1 metadata queries with single batched queries (MySQL, PostgreSQL, Redshift)
- Fix slow Redis key browsing by pipelining TYPE and TTL commands in a single round trip instead of 3 sequential commands per key
- Fix slow SQL export startup by batching COUNT(*) queries via UNION ALL and batching dependent sequence/type lookups
- Fix slow AI Chat schema loading by fetching all foreign keys in a single bulk query instead of per-table

## [0.13.0] - 2026-03-04

### Added

- Redis database support with key-value browsing, database-level sidebar (db0–db15), TTL management, and interactive CLI
- TablePlus-compatible database URL handling: `open -a TablePro "postgresql://user@host/db"` with support for schema switching, table opening, filters, color, and environment tags

### Fixed

- Fix sidebar search field and main content area background colors to blend with macOS vibrancy
- Fix POINT and geometry columns showing blank values in MySQL and wrong type label in sidebar

## [0.12.0] - 2026-03-03

### Added

- Amazon Redshift database support
- Deep link support via `tablepro://` URL scheme for opening connections, tables, queries, and importing connections
- "Copy as URL" context menu action on connections to copy connection details as a URL string (e.g., `mysql://user:pass@host/db`)
- Auto-show inspector option: automatically open the right sidebar when selecting a row (Settings > Data Grid)
- ENUM and SET columns now open their picker on single click with a chevron indicator, matching boolean column behavior
- Homebrew Cask installation via `brew install --cask tablepro`

### Fixed

- "Table not found" error when switching databases within the same connection (Cmd+K) while a table tab is open
- Right sidebar state now persists across native window-tabs instead of resetting to closed

## [0.11.1] - 2026-03-02

### Fixed

- MySQL second tab showing empty rows due to premature coordinator teardown during native macOS tab group merging
- MongoDB tab name showing "MQL Query" instead of collection name when using bracket notation `db["collection"].find()`

## [0.11.0] - 2026-03-02

### Added

- Environment color indicator: subtle toolbar tint based on connection color for at-a-glance environment identification
- Import database connections from SSH tunnel URLs (e.g., `mysql+ssh://`, `postgresql+ssh://`)
- Connection groups for organizing database connections into folders with colored headers

### Fixed

- Toolbar briefly showing "MySQL" and missing version (e.g., "MongoDB" instead of "MongoDB 8.2.5") when opening a new tab
- Keyboard shortcuts not working (beep sound) after connecting from welcome screen until a second tab is opened
- Toolbar overflow menu showing only one item and missing all other buttons when window is narrow
- AI chat showing "SQL" language label and missing syntax highlighting for MongoDB code blocks

### Changed

- Refactored toolbar to use individual `ToolbarItem` entries with `Label` for native macOS overflow behavior, and moved History/Export/Import to `.secondaryAction` overflow menu
- Redesigned right sidebar detail pane with compact field layout and type-aware editors

## [0.10.0] - 2026-03-01

### Added

- Support for multiple independent database connections in separate windows with per-window session isolation
- MongoDB database support
- Custom About window with version info and links (Website, GitHub, Documentation)
- Import database connections from URL/connection string (e.g., `postgresql://user:pass@host:5432/db`)
- Release notes in Sparkle update window

### Fixed

- New row (Cmd+I) and duplicated row not appearing in datagrid until manual refresh
- PostgreSQL SSH tunnel connections failing with "no encryption" due to SSL config not being preserved
- PostgreSQL SSL `sslrootcert` passed unconditionally to libpq, causing certificate verification failure even in `Required` mode

## [0.9.2] - 2026-02-28

### Fixed

- Fix app bundle not ad-hoc signed — signing step was unreachable when no dylibs were bundled

## [0.9.1] - 2026-02-28

### Fixed

- Fix Sparkle auto-update failing with "improperly signed" error — release ZIPs now preserve framework symlinks and include proper ad-hoc code signatures

## [0.9.0] - 2026-02-28

### Added

- Vim keybindings for SQL editor (Normal/Insert/Visual modes, motions, operators, :w/:q commands) with toggle in Editor Settings
- `^` and `_` motions (first non-blank character) in Vim normal, visual, and operator-pending modes
- `:q` command to close current tab in Vim command-line mode
- PostgreSQL schema switching via ⌘K database switcher (browse and switch between schemas like `public`, `auth`, custom schemas)

### Changed

- Convert QueryHistoryStorage and QueryHistoryManager from callback-based async dispatch to native Swift async/await — eliminates double thread hops per history operation
- Consolidate ExportService @Published properties into single state struct — reduces objectWillChange events from 7 per batch to 1
- Consolidate ImportService @Published properties into single state struct — reduces objectWillChange events during SQL import
- Replace DispatchQueue.main.asyncAfter chains in AppDelegate startup with structured Task-based retry loops
- Merge 3 identical Combine notification subscriptions in SidebarViewModel into Publishers.Merge3
- Make AIChatStorage encoder/decoder static — shared across all instances instead of duplicated

### Fixed

- Cell edit showing modified background but displaying original value until save (reloadData during active editing ignored by NSTableView, updateNSView blocked by editedRow guard)
- Undo on inserted row cell edit not syncing insertedRowData (stale values after undo)
- Vim Escape key not exiting Insert/Visual mode when autocomplete popup is visible (popup's event monitor consumed the key)
- Copy (Cmd+C) and Cut (Cmd+X) not working in SQL editor — clipboard retained old value due to CodeEditTextView's copy: silently failing
- Vim yank/delete operations not syncing to system clipboard (register only stored text internally)
- Vim word motions (`w`, `b`, `e`) using two-class word boundary detection instead of correct three-class (word chars, punctuation, whitespace)
- Vim visual mode selection now correctly includes cursor character (inclusive selection matching real Vim behavior)
- Arrow keys now work in Vim visual/normal mode (mapped to h/j/k/l instead of bypassing the Vim engine)
- Vim block cursor now follows the moving end of the selection in visual mode instead of staying at the anchor
- Vim visual mode selection highlight now renders visibly (trigger needsDisplay after programmatic selection)
- Fix event monitor leaks in SQL editor — `deinit` now cleans up NSEvent monitors, notification observers, and work items that leaked when CodeEditSourceEditor never called `destroy()`
- Fix unbounded memory growth from NativeTabRegistry holding full QueryTab objects (including RowBuffer references) — registry now stores lightweight TabSnapshot structs
- Fix SortedRowsCache storing full row copies — now stores index permutations only, halving sorted-tab memory
- Fix schema provider memory leak — shared providers are now reference-counted with 5s grace period removal when all windows for a connection close
- Fix duplicate schema fetches in InlineSuggestionManager — now shares the coordinator's SQLSchemaProvider instead of maintaining a separate cache
- Fix background tabs retaining full result data indefinitely — RowBuffer eviction frees memory for inactive tabs (re-fetched on switch back)
- Fix InMemoryRowProvider bulk cache eviction — now uses proximity-based eviction keeping entries near current scroll position
- Fix stale tabRowProviders entries when tab IDs change without count changing
- Fix crash on macOS 14.x caused by `_strchrnul` symbol not found in libpq.5.dylib — switch libpq and OpenSSL from dynamic Homebrew linking to vendored static libraries built with MACOSX_DEPLOYMENT_TARGET=14.0
- Fix duplicate tabs and lag when inserting SQL from AI Chat or History panel with multiple window-tabs open — notification handlers now only fire in the key window
- Fix "Run in New Tab" race condition in History panel — replaced fragile two-notification + 100ms delay pattern with a single atomic notification
- Fix MainContentCoordinator deinit Task that may never execute — added explicit teardown() method with didTeardown guard and orphaned schema provider purge
- Fix SQLEditorCoordinator deinit deferring InlineSuggestionManager cleanup to Task — added explicit destroy() lifecycle and didDestroy guard with warning log
- Fix ExportService while-true batch loops not checking Task.isCancelled — cancelled exports now stop promptly instead of running all remaining batches
- Fix DataGridView full column reconfiguration on every resultVersion bump — narrowed rebuild condition to only trigger when transitioning from empty state
- Fix ConnectionHealthMonitor fixed 30s interval that delays failure detection — added checkNow() with wakeUpContinuation for immediate health checks and exponential backoff
- Fix HistoryPanelView and TableStructureView asyncAfter copy-reset timers not cancellable — replaced with cancellable Task pattern
- Fix MainContentView redundant onChange handler causing cascading re-renders on tab/table changes
- Fix DatabaseManager notification observer creating unnecessary Tasks when self is already deallocated — added guard let self before Task creation

## [0.8.0] - 2026-02-27

### Changed

- Refactored sidebar table list to MVVM architecture with testable SidebarViewModel
- Extracted TableRow and context menu into separate files (TableRowView.swift, SidebarContextMenu.swift)
- Migrated to native macOS window tabs (`NSWindow` tabbing) — tab bar is now rendered by macOS itself, identical to Finder/Safari/Xcode tabs with automatic dark/light mode support, drag-to-reorder, and "Merge All Windows" for free
- Each tab is a full independent window with its own sidebar, editor, and state — no more shared tab manager or ZStack keep-alive pattern
- New Tab (Cmd+T) creates a native macOS window tab; Close Tab (Cmd+W) closes the native tab
- Tab switching (Cmd+Shift+[/], Cmd+1-9) now uses native macOS tab navigation
- Sidebar table selection is per-window-tab (independent of other tabs)
- Tab persistence now saves/restores combined state from all native window tabs via NativeTabRegistry; restored tabs reopen as individual native window tabs
- Sidebar table click navigates in-place when no unsaved changes; opens new native tab when dirty
- FK navigation follows the same in-place/new-tab behavior based on unsaved changes
- "Show All Tables" now opens metadata query in a new native tab instead of appending to the current window
- Create Table success closes the create-table window and opens the new table in a fresh native tab
- Window title updates dynamically after navigate-in-place (sidebar click, FK navigation)

### Fixed

- Sidebar loses keyboard focus (arrow key navigation) after opening a second table tab
- Sidebar active state flash and loss when clicking a table that opens in a new native window tab — removed the async revert; each window now re-syncs its sidebar via `NSWindow.didBecomeKeyNotification`, and programmatic syncs skip navigation via an early-return guard
- Sidebar loses active state when opening a second table in a new native window tab — `handleTabSelectionChange` now calls `syncSidebarToCurrentTab()` so the new window's empty `localSelectedTables` is seeded from the restored tab
- Sidebar now refreshes immediately after switching databases via Cmd+K — clears `session.tables` during the switch so `SidebarView.onChange` triggers `loadTables()` against the new database without requiring a manual refresh
- Cmd+W in empty state (after all tabs are cleared) now closes the connection window and disconnects, instead of doing nothing
- Fix Cmd+K database switch flooding all windows with error alerts — `.refreshAll` broadcast caused every window to re-execute its table query against the wrong database; now only the current tab re-executes, and only if its table exists in the new database
- Fix clicking a table in the sidebar replacing the current tab instead of opening a new native tab
- Fix clicking a table from a query tab overwriting the SQL editor instead of opening a separate table tab
- Tab persistence no longer overwrites combined state from all windows when a single window saves — uses NativeTabRegistry for combined state
- Query text editing in one window no longer corrupts other windows' persisted tab state
- Fix Cmd+W on any tab disconnecting the session and showing welcome screen — now only disconnects when the last main window is closed
- Fix Cmd+T from empty state creating two native tabs instead of one — now adds a query tab to the current window
- Fix clicking a table in the sidebar from empty state not opening the table — now creates a table tab in the current window
- Fix native tab title showing "SQL Query" instead of the table name when opening a table from empty state
- Fix Cmd+W on the last tab disconnecting the session instead of returning to empty state

### Removed

- Removed broken SidebarFocusRestorer (non-functional NSViewRepresentable focus hack)
- Removed dead code: unused onTablePro callback, single-table toggle methods
- Custom AppKit tab bar (NativeTabBarView) — replaced by native macOS window tab bar
- Removed vestigial multi-tab code: `performDirectTabSwitch`, `skipNextTabChangeOnChange`, `tabPendingChanges`, `tabSelectionCache`, `lastFlushTime`, `filterStateSavedExternally`, `flushSelectionCache`, `duplicateTab`, `togglePin`, `selectTab`, `switchToDatabase` (legacy)

### Performance

- Cache SQLSchemaProvider per connection so new native tabs reuse the already-loaded schema instead of re-fetching tables and columns from the database (saves 500ms-2s per tab)
- Schema loading now runs in background, no longer blocks the data query from starting — table data appears immediately while autocomplete schema loads concurrently
- Remove unconditional 100ms sleep in `waitForConnectionAndExecute` when connection is already established
- Defer `loadTableMetadataIfNeeded` until after the tab's first query completes, avoiding a redundant DB round-trip during tab initialization
- Replace `@ObservedObject dbManager` in ContentView with targeted `@State` + `onReceive` — eliminates O(N) view cascade where every window re-rendered on any DatabaseManager state change
- Remove `@StateObject dbManager` from TableProApp — prevents app-level body re-evaluation on every DatabaseManager publish
- Batch `connectToSession` session mutations into a single `activeSessions` write — reduces 5 separate `objectWillChange` publishes to 1
- Remove redundant `DatabaseManager.updateSession` calls in tab change handlers — NativeTabRegistry already handles persistence, eliminating unnecessary `@Published` cascades
- Add initialization guard to `initializeAndRestoreTabs` preventing duplicate query execution from racing `.task` and `onChange(of: selectedTabId)` paths
- Replace `onChange(of: DatabaseManager.shared.currentSession?.*)` with per-window `onReceive` filtered by connection ID — stops SwiftUI from tracking the global DatabaseManager singleton as a dependency
- Guard health monitor status writes to skip no-op `.connected` → `.connected` transitions — eliminates idle 30-second cascade on all windows
- Extract all menu commands into `AppMenuCommands` struct — `AppState` changes now only re-evaluate menu items, not the Scene body / all WindowGroups
- Add `isContentViewEquivalent(to:)` comparison on `ConnectionSession` — skips `@State` writes when only `tabs`, `selectedTabId`, or `lastActiveAt` changed, preventing O(N) MainContentView.init cascade across windows

## [0.7.0] - 2026-02-25

### Added

- Quick search and filter rows can now be combined — when both are active, their WHERE conditions are joined with AND
- Foreign key columns now show a navigation arrow icon in each cell — click to open the referenced table filtered by the FK value

### Changed

- Metadata queries (columns, FKs, row count) now run on a dedicated parallel connection, eliminating 200-300ms delay for FK arrows and pagination count on initial table load
- Approximate row count from database metadata displays instantly with data; exact count refines silently in the background
- Show warning indicator on filter presets referencing columns not in current table
- Increase filter row height estimate for better accessibility support
- FK navigation now uses dedicated FilterStateManager.setFKFilter API instead of direct property manipulation
- Add syntax highlighting to Import SQL file preview
- XLSX export now enforces the Excel row limit (1,048,576) per sheet and uses autoreleasepool per row to reduce peak memory during large exports
- Multiline cell values now use a scrollable overlay editor instead of the constrained field editor, enabling proper vertical scrolling and line navigation during inline editing
- AnyChangeManager now uses a reference-type box for lazy initialization, avoiding Combine pipeline creation during SwiftUI body evaluation
- DataGridView identity check moved before AppSettingsManager read to skip settings access when nothing has changed
- DataGridView async column width write-back now uses an isWritingColumnLayout guard to prevent two-frame bounce
- Tab switch flushPendingSave debounced to skip redundant saves within 100ms of rapid tab switching
- SQL editor frame-change notification throttled to 50ms to avoid redundant syntax highlight viewport recalculation on every keystroke
- SQL editor text binding sync now uses O(1) NSString length pre-check before O(n) full string equality comparison
- Toolbar executing state now fires a single objectWillChange instead of double-publishing isExecuting and connectionState
- Row provider onChange handlers coalesced into a single trigger to avoid redundant InMemoryRowProvider rebuilds
- SQL import now uses file-size estimation instead of a separate counting pass, eliminating the double-parse overhead for large files
- History cleanup COUNT + DELETE now wrapped in a single transaction to reduce journal flushes
- SQLite `fetchTableMetadata` now caps row count scan at 100k rows to avoid full table scans on large tables
- SQLite `fetchIndexes` uses table-valued pragma functions in a single query instead of N+1 separate PRAGMA calls
- MySQL empty-result DESCRIBE fallback now only triggers for SELECT queries, avoiding redundant round-trips for non-SELECT statements
- Remove redundant `String(query)` copy in MariaDB query execution
- MySQL result fetching now uses `mysql_use_result` (streaming) instead of `mysql_store_result` (full buffering), so only the capped row count is held in memory instead of the entire server result set
- Instant pagination via approximate row count — MySQL/PostgreSQL tables now show "~N rows" immediately with data, then refine to exact count in background
- QueryTab uses value-based equality for SwiftUI diffing, eliminating unnecessary ForEach re-renders on tab array writes
- Cached static regex for `extractTableName`, `SQLiteDriver.stripLimitOffset`, and SQL function expressions to avoid per-call compilation
- Static NumberFormatter in status bar to avoid per-render locale resolution
- Batch `TableProTabSmart` field writes into single array store to avoid 14 CoW copies per query execution
- Tab persistence writes moved off main thread via `Task.detached`
- Single history entry per SQL import instead of per-statement recording
- WAL mode enabled for query history SQLite database
- Merged `fetchDatabaseMetadata` into single query for MySQL and PostgreSQL
- Health ping now uses dedicated metadata driver to avoid blocking user queries
- SSH tunnel setup extracted into shared helper to eliminate code duplication
- PostgreSQL DDL queries restructured with `async let` for cleaner dispatch (sequential on serial connection queue)
- Cancel query connection now uses 5-second connect timeout
- PostgreSQL connection parameters properly escaped for special characters
- SQLite `fetchAllColumns` overridden with single `sqlite_master` + `pragma_table_info` query
- Eliminated intermediate `[UInt8]` buffer in MySQL and PostgreSQL field extraction
- Column layout sync gated behind user-resize flag to skip O(n) loop on cursor moves
- Column width calculation uses monospace character arithmetic instead of per-row CoreText calls
- DataChangeManager maintains change index incrementally instead of full O(n) rebuild
- JSON export buffers writes per row instead of per field
- `SQLFormatterService` uses NSMutableString for keyword uppercasing and integer counter for placeholders
- SQLContextAnalyzer uses single alternation regex and single-pass state machine for string/comment detection
- `escapeJSONString` iterates UTF-8 bytes instead of grapheme clusters
- `AppSettingsStorage` caches JSONDecoder/JSONEncoder as stored properties
- `AppSettingsManager` stores validated settings in memory after didSet
- `FilterSettingsStorage` uses tracked key set instead of loading full plist
- Keychain saves use `SecItemAdd` + `SecItemUpdate` upsert pattern instead of delete + add
- Autocomplete `detectFunctionContext` uses index tracking instead of character-by-character string building

### Fixed

- Fix AND/OR filter logic mode ignored in query execution — preview showed correct OR logic but actual query always used AND
- Fix filter panel state (filters, visibility, quick search, logic mode) not preserved when switching between tabs
- Fix foreign key navigation filter being wiped when switching to a new tab (tab switch restore overwrote FK filter state)
- Fix pagination count appearing 200-300ms after data loads — approximate row count from database metadata now displays instantly with data, exact count refines silently in the background
- Fix foreign key navigation arrows and pagination count appearing with visible delay on initial table load — metadata now fetches on a dedicated parallel connection concurrent with the main query
- Fix LibPQ parameterized query using Swift `deallocate()` for `strdup`-allocated memory instead of `free()`
- FTS5 search input now sanitized to prevent parse errors from special characters like \*, OR, AND
- Fix SQL export corrupting newline/tab/backslash characters for PostgreSQL and SQLite (MySQL-style backslash escaping was incorrectly applied to all database types)
- Fix PostgreSQL SQL export failing to import when types/sequences already exist (`DROP IF EXISTS` now always emitted for dependent types and sequences)
- Fix PostgreSQL SQL export missing `CREATE TYPE` definitions for enum columns, causing import errors
- Fix PostgreSQL DDL tab not showing enum type definitions used by table columns
- Fix compilation error for PostgreSQL dependent sequences export (`fetchDependentSequences` missing from `DatabaseDriver` protocol)
- Fix PostgreSQL LIKE/NOT LIKE expressions missing `ESCAPE '\'` clause, causing wildcard escaping (`\%`, `\_`) to be treated as literal characters
- Fix SQLite regex filter silently degrading to LIKE substring match instead of being excluded from the WHERE clause

## [0.6.4] - 2026-02-23

### Fixed

- Fix PostgreSQL SQL export failing to fetch DDL for tables (passed quoted identifier instead of raw table name to catalog queries)

## [0.6.3] - 2026-02-23

### Changed

- Extract shared `performDirectTabSwitch` into `MainContentCoordinator` to eliminate duplicate tab-switch logic
- Welcome window now uses native macOS frosted glass translucency (NSVisualEffectView with behind-window blending)

### Fixed

- Auto-detect MySQL vs MariaDB server type from version string to use correct timeout variable (`max_execution_time` for MySQL, `max_statement_time` for MariaDB)
- Improved tab switching performance by caching row providers and change managers across SwiftUI render cycles
- Eliminated selection sync feedback loop causing redundant DataGridView updates during tab switch
- Enabled NSTableView row view recycling to reduce heap allocations during scrolling
- Reduced SwiftUI re-render cascades by batching @Published mutations during tab switch
- Improved DataGrid scrolling performance:
    - Row views now recycled via NSTableView's reuse pool instead of allocating new objects per scroll
    - Replaced O(n) String.count with O(1) NSString.length for large cell value truncation
    - Replaced expensive NSFontDescriptor.symbolicTraits checks with O(1) pointer equality on cached fonts
    - Added layerContentsRedrawPolicy and canDrawSubviewsIntoLayer to reduce compositing overhead
    - Cached NULL display string locally instead of per-cell singleton access
    - Cached AnyChangeManager to avoid per-render allocation with Combine subscriptions
    - Deferred accessibility label generation to when VoiceOver is active
    - Removed unnecessary async dispatch in focusedColumn, collapsed two reloadData calls into one

## [0.6.2] - 2026-02-23

### Changed

- Replace generic SwiftUI colors with native macOS system colors (`Color(nsColor: .system*)` instead of `Color.red/green/blue/orange`) for proper dark mode, vibrancy, and accessibility adaptation
- Replace hardcoded opacity on semantic colors with `quaternaryLabelColor`/`tertiaryLabelColor`
- Use `shadowColor` instead of `Color.black` for shadows
- Replace iOS-style Capsule badges with RoundedRectangle

## [0.6.1] - 2026-02-23

### Fixed

- Fixed all 45 performance issues identified in PERFORMANCE.md audit:
    - **Memory:** RowBuffer reference wrapper for QueryTab (MEM-1/2), index-based sort cache (MEM-3), streaming XLSX export with inline strings (MEM-4/15), driver-level row limits cap at 100K rows (MEM-5), removed redundant String deep copies (MEM-6), weak driver reference in SQLSchemaProvider (MEM-9), undo stack depth cap (MEM-10), dictionary-based tab pending changes (MEM-11), weak self in Task captures (MEM-12), clear cached data on disconnect (MEM-13), AI chat message cap (MEM-14)
    - **CPU:** Removed unicodeScalars.map in MariaDB/PostgreSQL drivers (CPU-1/2), cached 100+ regex patterns in SQLFormatterService (CPU-3/5/8/9/10), async Keychain reads (CPU-4), cached stripLimitOffset/extractTableName/isDangerousQuery regex (CPU-6/13/14), cached CSV decimal regex (CPU-7), O(1) change lookup index (CPU-11), removed unused loadPassword call (CPU-12)
    - **Data handling:** Auto-append LIMIT 10000 for unprotected queries (DAT-1), driver-level row limit cap for MySQL/PostgreSQL (DAT-2), SQLite row limit cap at 100K (DAT-3), batch fetchAllColumns via INFORMATION_SCHEMA (DAT-4), index permutation sort cache (DAT-5), cached InMemoryRowProvider in @State (DAT-6), clipboard 50K row cap (DAT-7), Int-based row IDs replacing UUID allocation (DAT-8)
    - **Network:** Phase 2 metadata cache check (NET-1), connect_timeout for LibPQ (NET-2), driver-level cancelQuery via mysql_kill/PQcancel/sqlite3_interrupt (NET-3), isLoading guard for sidebar (NET-4), reuse cached schema for AI chat (NET-5)
    - **I/O:** Throttled history cleanup (IO-1), async history storage migration (IO-2), consolidated onChange handlers (IO-3)

## [0.6.0] - 2026-02-22

### Added

- Inline AI suggestions (ghost text) in the SQL editor — auto-triggers on typing pause, Tab to accept, Escape to dismiss
- Schema-aware inline suggestions — AI now uses actual table/column names from the connected database (cached with 30s TTL, respects `includeSchema` and `maxSchemaTables` settings)
- AI feature highlight row on onboarding features page
- Added VoiceOver accessibility labels to custom controls: data grid (table view, column headers, cells), filter panel (logic toggle, presets, action buttons, filter row controls), toolbar buttons (connection switcher, database switcher, refresh, export, import, filter toggle, history toggle, inspector toggle), editor tab bar (tab items, close buttons, add tab button), and sidebar (table/view rows, search clear button)

### Changed

- Migrated notification observers in `MainContentCommandActions` from Combine publishers (`.publisher(for:).sink`) to async sequences (`for await` over `NotificationCenter.default.notifications(named:)`) — removes `AnyCancellable` storage in favor of `Task` handles with proper cancellation on deinit
- Migrated tab state persistence from UserDefaults to file-based storage in Application Support — prevents large JSON payloads from bloating the plist loaded at app launch, with automatic one-time migration of existing data
- Refactored menu and toolbar commands from NotificationCenter to `@FocusedObject` pattern — menu commands and toolbar buttons now call `MainContentCommandActions` methods directly instead of posting global notifications, with context-aware routing for structure view operations
- Redesigned connection form with tab-based layout (General / SSH Tunnel / SSL/TLS / Advanced), replacing the single-scroll layout
- Revamped connection form UI to use native macOS grouped form style (`Form`/`.formStyle(.grouped)`) with `LabeledContent` for automatic label-value alignment and `Section` headers — replacing the previous hand-rolled `VStack` layout with custom `FormField` component
- Removed unused `FormField` component and helper methods (`iconForType`, `colorForType`)
- SQLite connections now only show General and Advanced tabs (SSH/SSL hidden)
- Added async/await wrapper methods to `QueryHistoryStorage` — existing completion-handler API preserved for compatibility, new `async` overloads use `withCheckedContinuation` for modern Swift concurrency callers

### Fixed

- Fixed TOCTOU race condition in `SQLiteDriver` — replaced `nonisolated(unsafe)` + DispatchQueue pattern with a dedicated actor (`SQLiteConnectionActor`) that serializes all sqlite3 handle access, preventing concurrent task races on the connection state
- Consolidated multiple `.sheet(isPresented:)` modifiers in `MainContentView` into a single `.sheet(item:)` with an `ActiveSheet` enum — fixes SwiftUI anti-pattern where only the last `.sheet` modifier reliably activates
- Replaced blocking `Process.waitUntilExit()` calls in `SSHTunnelManager` with async `withCheckedContinuation`-based waiting, and replaced the fixed 1.5s sleep with active port probing — SSH tunnel setup no longer blocks the actor thread, keeping the UI responsive during connection
- Eliminated potential deadlocks in `MariaDBConnection` and `LibPQConnection` — replaced all `queue.sync` calls (in `disconnect`, `deinit`, `isConnected`, `serverVersion`) with lock-protected cached state and `queue.async` cleanup, preventing deadlocks when callbacks re-enter the connection queue
- SQL editor now respects the macOS accessibility text size preference (System Settings > Accessibility > Display > Text Size) — the user's chosen font size is scaled by the system's preferred text size factor, with live updates when the setting changes
- Fixed retain cycle in `UpdaterBridge` — `.assign(to:on:self)` retains self strongly; replaced with `.sink` using `[weak self]`
- Fixed leaked NotificationCenter observer in `SQLEditorCoordinator` — observer token is now stored and removed in `destroy()`
- Eliminated tab switching delay — replaced view teardown/recreation with `ZStack`+`ForEach` to keep NSViews alive, moved tab persistence I/O to background threads, skipped unnecessary change-tracking deep copies, and coalesced redundant inspector/sidebar updates during tab switch
- Reduced tab-switch CPU spikes from 40-60% to ~10-20% by eliminating redundant `reloadData()` calls: `configureForTable` no longer triggers a reload during tab switch (single controlled bump instead of 2-3), `onChange(of: resultColumns)` is suppressed while the switch is in progress, and `DataGridView.updateNSView` skips all heavy work when the data identity hasn't changed
- Table open now shows data instantly — split `executeQueryInternal` into two phases: rows display immediately after SELECT completes, metadata (columns, FKs, enums, row count) loads in the background without blocking the grid
- Eliminated 20-80ms overhead when clicking an already-open table in the sidebar — `openTableTab` short-circuits immediately, and `TableProTabSmart` no longer fires `@Published` when the selected tab hasn't changed
- Keychain `SecItemAdd` return values are now checked and logged — previously, failed writes (e.g. `errSecDuplicateItem`, `errSecInteractionNotAllowed`) were silently discarded, risking password loss
- Added `kSecAttrService` to all Keychain queries across `ConnectionStorage`, `LicenseStorage`, and `AIKeyStorage` — items now have a proper service identifier, preventing potential collisions with other apps
- Ensured proper cleanup for `@State` reference type tokens — tracked untracked `Task` instances in `ImportDialog` (file selection), `AIProviderEditorSheet` (model fetching, connection test), and added `onDisappear` cancellation to prevent leaked work after view dismissal
- Replaced `.onAppear` with `.task` for I/O operations in `ConnectionTagEditor` — uses SwiftUI-idiomatic lifecycle-tied loading instead of `onAppear` which can re-fire on navigation

## [0.5.0] - 2026-02-19

### Changed

- AI chat panel — native macOS inspector styling: removed iOS-style chat bubbles, flattened message layout with role headers and compact spacing, reduced heading sizes for narrow sidebar, inline typing indicator without pill background
- **AppKit → SwiftUI migration:** migrated 5 NSPopover controllers (Enum, Set, TypePicker, JSONEditor, ForeignKey) to SwiftUI content views with a shared `PopoverPresenter` utility — eliminates manual `NSEvent` monitors, `NSPopoverDelegate`, and singleton patterns
- **AppKit → SwiftUI migration:** replaced `KeyEventHandler` NSViewRepresentable with native `.onKeyPress()` modifiers (macOS 14+) in DatabaseSwitcherSheet and WelcomeWindowView
- **AppKit → SwiftUI migration:** replaced AppKit history panel (5 files: `HistoryPanelController`, `HistoryListViewController`, `QueryPreviewViewController`, `HistoryTableView`, `HistoryRowView`) with single pure SwiftUI `HistoryPanelView` using `HSplitView`, `List` with selection, context menus, and swipe-to-delete
- **AppKit → SwiftUI migration:** replaced `ExportTableOutlineView` (NSOutlineView, 757 lines across 2 files) with SwiftUI `ExportTableTreeView` using `List`, `DisclosureGroup`, and tristate checkboxes (~146 lines)
- **Design tokens:** replaced hardcoded `Color.secondary.opacity(0.6)` with system `Color(nsColor: .tertiaryLabelColor)` in `DesignConstants` and `ToolbarDesignTokens` for proper semantic color

### Added

- AI chat panel shows "Set Up AI Provider" empty state when no AI provider is configured, with a button to open Settings
- AI chat panel — right-side panel for AI-assisted SQL queries with multi-provider support (Claude, OpenAI, OpenRouter, Ollama, custom endpoints)
- AI provider settings — configure multiple AI providers in Settings > AI with API key management (Keychain), endpoint configuration, model selection, and connection testing
- AI feature routing — map AI features (Chat, Explain Query, Fix Error, Inline Suggestions) to specific providers and models
- AI schema context — automatically includes database schema, current query, and query results in AI conversations for context-aware assistance
- AI chat code blocks — SQL code blocks in AI responses include Copy and Insert to Editor buttons
- AI chat markdown rendering — replaced custom per-line AttributedString parsing with MarkdownUI library for full CommonMark + GitHub Flavored Markdown support (proper lists, tables, blockquotes, headers, strikethrough)
- Per-connection AI policy — control AI access per connection (Always Allow, Ask Each Time, Never) in the connection form
- Toggle AI Chat keyboard shortcut (`⌘⇧L`) and toolbar button
- Tab reuse setting — opt-in option in Settings > Tabs to reuse clean table tabs when clicking a new table in the sidebar (off by default)
- Structure view: full undo/redo support (⌘Z / ⇧⌘Z) for all column, index, and foreign key operations
- Structure view: database-specific type picker popover for the Type column — searchable, grouped by category (Numeric, String, Date & Time, Binary, Other), supports freeform input for parametric types like `VARCHAR(255)`
- Structure view: YES/NO dropdown menu for Nullable, Auto Inc, and Unique columns (replaces freeform text input)
- Structure view: "Don't show again" toggle in SQL preview sheet now correctly skips the review step on future saves
- SQL autocomplete: new clause types — RETURNING, UNION/INTERSECT/EXCEPT, OVER/PARTITION BY, USING, DROP/CREATE INDEX/VIEW
- SQL autocomplete: smart clause transition suggestions (e.g., WHERE after FROM, HAVING after GROUP BY, LIMIT after ORDER BY)
- SQL autocomplete: qualified column suggestions (`table.column`) in JOIN ON clauses and `table.*` in SELECT
- SQL autocomplete: compound keyword suggestions — `IS NULL`, `IS NOT NULL`, `NULLS FIRST`, `NULLS LAST`, `ON CONFLICT`, `ON DUPLICATE KEY UPDATE`
- SQL autocomplete: richer column metadata in suggestions (primary key, nullability, default value, comment)
- SQL autocomplete: keyword documentation in completion popover
- SQL autocomplete: expanded keyword and function coverage — window functions, PostgreSQL/MySQL-specific, transaction, DCL, aggregate, datetime, string, numeric, JSON
- SQL autocomplete: context-aware suggestions for ALTER TABLE, INSERT INTO, CREATE TABLE, and COUNT(\*)
- SQL autocomplete: improved fuzzy match scoring — prefix and contains matches rank above fuzzy-only matches
- Keyboard shortcut customization in Settings > Keyboard — rebind any menu shortcut via press-to-record UI, with conflict detection and "Reset to Defaults" support
- Keyboard shortcut for Switch Connection (`⌘⌥C`) — quickly open the connection switcher popover from the menu or keyboard

### Changed

- **Layout architecture:** replaced `SplitViewMinWidthEnforcer` NSViewRepresentable hack with proper AppDelegate-based inspector split view configuration — eliminates KVO observation, 300ms sleep, and recursive view tree traversal
- **Inspector data flow:** replaced manual snapshot syncing (`syncRightPanelSnapshotData()` + 5 `onChange` handlers) with `InspectorContext` value type passed directly through the view hierarchy via `@Binding`
- **Right panel state:** `RightPanelState` no longer holds snapshot copies of coordinator data or a weak coordinator reference — it now only manages panel visibility, tab state, and owned objects
- **AI chat panel:** receives `currentQuery: String?` parameter instead of a `MainContentCoordinator` reference — better separation of concerns
- **Sidebar save:** replaced `.saveSidebarChanges` notification with direct closure (`RightPanelState.onSave`) set by the notification handler
- Structure tab grid columns now auto-size to fit content on data load
- Structure view column headers and status messages are now localized
- SQL autocomplete: 50ms debounce for completion triggers to reduce unnecessary work
- SQL autocomplete: fuzzy matching rewritten for O(1) character access performance

### Fixed

- **Structure view:** undo/redo (⌘Z / ⇧⌘Z) now works for all schema editing operations — previously non-functional
- **Structure view:** undo-delete no longer duplicates existing rows in the grid
- **Structure view:** deleting a new (unsaved) item then undoing correctly re-adds it
- **Structure view:** save button now disabled when validation errors exist (empty column names/types)
- **Structure view:** validation now rejects indexes and foreign keys referencing columns pending deletion
- **Structure view:** multi-column foreign keys are correctly preserved instead of being truncated to single-column
- **Structure view:** renaming a MySQL/MariaDB column now uses `CHANGE COLUMN` instead of `MODIFY COLUMN` (which cannot rename)
- **Structure view:** eliminated redundant `discardChanges()` and `loadSchemaForEditing()` calls on save and initial load
- **PostgreSQL:** DDL tab now includes PRIMARY KEY, UNIQUE, CHECK, and FOREIGN KEY constraints plus standalone indexes
- **PostgreSQL:** primary key columns are now correctly detected and displayed in the structure grid
- **Security:** escape table and database names in all driver schema queries to prevent SQL injection from names containing special characters
- **SQL editor:** undo/redo (⌘Z / ⇧⌘Z) now works correctly (was blocked by responder chain selector mismatch)
- **SQL autocomplete:** clause detection now works correctly inside subqueries
- **SQL autocomplete:** block comment detection no longer treats `--` inside `/* */` as a line comment
- **SQL autocomplete:** database-specific type keywords (e.g., PostgreSQL `JSONB`, MySQL `ENUM`) now appear in suggestions
- **SQL autocomplete:** schema suggestions no longer disappear after CREATE TABLE
- **SQL autocomplete:** function completion now inserts `COUNT()` with cursor between parentheses instead of `COUNT(`
- **SQL autocomplete:** RETURNING suggestions now work after INSERT INTO and after closed `VALUES (...)` parentheses
- **SQL autocomplete:** CREATE INDEX ON suggests columns from the referenced table instead of table names
- **SQL autocomplete:** transition keywords (WHERE, JOIN, ORDER BY) no longer buried under columns at clause boundaries
- **SQL autocomplete:** schema-qualified names (e.g., `schema.table.column`) handled correctly
- **Data grid:** column order no longer flashes/swaps when sorting (stable identifiers for layout persistence)
- **Data grid:** "Copy Column Name" and "Filter with column" context menu actions no longer copy sort indicators (e.g., "name 1▲")
- **SQL generation:** ALTER TABLE, DDL, and SQL Preview statements now consistently end with a semicolon
- **AI chat:** "Ask Each Time" connection policy now shows a confirmation dialog before sending data to AI — previously silently fell through to "Always Allow"

### Removed

- Deleted unused `StructureTableCoordinator.swift` (~275 lines of dead code)
- Deleted 5 dead NSToolbar files (`ToolbarController`, `ToolbarWindowConfigurator`, `ToolbarItemFactory`, `ToolbarItemIdentifier`, `ToolbarHostingViews`) — never referenced by active code
- Removed `SplitViewMinWidthEnforcer` struct from `ContentView.swift`
- Removed `.saveSidebarChanges` notification definition and subscription

## [0.4.0] - 2026-02-16

### Added

- SQL Preview button (eye icon) in toolbar to review all pending SQL statements before committing changes (⌘⇧P)
- Multi-column sorting: Shift+click column headers to add columns to the sort list; regular click replaces with single sort. Sort priority indicators (1▲, 2▼) are shown in column headers when multiple columns are sorted
- "Copy with Headers" feature (Shift+Cmd+C) to copy selected rows with column headers as the first TSV line, also available via context menu in the data grid
- Column width persistence within tab session: resized columns retain their width across pagination, sorting, and filtering reloads
- Dangerous query confirmation dialog for `DELETE`/`UPDATE` statements without a `WHERE` clause — summarizes affected queries before execution
- SQL editor horizontal scrolling for long lines without word wrapping
- Scroll-to-match navigation in SQL editor find panel
- GitHub Sponsors funding configuration

### Changed

- Raise minimum macOS version from 13.5 (Ventura) to 14.0 (Sonoma)
- Change Export/Import keyboard shortcuts from ⌘E/⌘I to ⇧⌘E/⇧⌘I to avoid conflicts with standard text editing shortcuts
- Configure URLSession to wait for network connectivity in analytics and license services
- Improve SQL statement parser to handle backslash escapes within string literals, preventing false positives in dangerous query detection

### Fixed

- Fix SQL editor not updating colors when switching between light and dark mode
- Fix sidebar retaining stale table selections and pending operations for tables that no longer exist after a database refresh

## [0.3.2] - 2026-02-14

### Fixed

- Fix launch crash on macOS 13 (Ventura) x86_64 caused by accessing `NSApp.appearance` before `NSApplication` is initialized during settings singleton setup

## [0.3.1] - 2026-02-14

### Fixed

- Fix syntax highlighting not applying after paste in SQL editor — defer frame-change notification so the visible range recalculates after layout processes the new text
- Fix data grid not refreshing after inserting a new row by incrementing `reloadVersion` on row insertion

## [0.3.0] - 2026-02-13

### Added

- AI chat panel — right-side panel for AI-assisted SQL queries with multi-provider support (Claude, OpenAI, OpenRouter, Ollama, custom endpoints)
- AI provider settings — configure multiple AI providers in Settings > AI with API key management (Keychain), endpoint configuration, model selection, and connection testing
- AI feature routing — map AI features (Chat, Explain Query, Fix Error, Inline Suggestions) to specific providers and models
- AI schema context — automatically includes database schema, current query, and query results in AI conversations for context-aware assistance
- AI chat code blocks — SQL code blocks in AI responses include Copy and Insert to Editor buttons
- Per-connection AI policy — control AI access per connection (Always Allow, Ask Each Time, Never) in the connection form
- Toggle AI Chat keyboard shortcut (`⌘⇧L`) and toolbar button

- Anonymous usage analytics with opt-out toggle in Settings > General > Privacy — sends lightweight heartbeat (OS version, architecture, locale, database types) every 24 hours to help improve TablePro; no personal data or queries are collected
- ENUM/SET column editor: double-click ENUM columns to select from a searchable dropdown popover, SET columns show a multi-select checkbox popover with OK/Cancel buttons
- PostgreSQL user-defined enum type support via `pg_enum` catalog lookup
- SQLite CHECK constraint pseudo-enum detection (e.g., `CHECK(col IN ('a','b','c'))`)
- Language setting in General preferences (System, English, Vietnamese) with full Vietnamese localization (637 strings)
- Connection health monitoring with automatic reconnection for MySQL/MariaDB and PostgreSQL — pings every 30 seconds, retries 3 times with exponential backoff (2s/4s/8s) on failure
- Manual "Reconnect" toolbar button appears when connection is lost or in error state

### Changed

- Migrate `Libs/*.a` static libraries to Git LFS tracking to reduce repository clone size
- Remove stale `.gitignore` entries for architecture-specific MariaDB libraries
- Replace `filter { }.count` with `count(where:)` across 7 files for more efficient collection counting
- Replace `print()` with `Logger` in documentation examples and remove from `#Preview` blocks
- Replace `.count > 0` with `!.isEmpty` in documentation example

### Fixed

- Fix launch crash on macOS 13 caused by missing `asyncAndWait` symbol in CodeEditSourceEditor 0.15.2 (API requires macOS 14+); updated dependency to track `main` branch which uses `sync` instead
- Escape single quotes in PostgreSQL `pg_enum` lookup and SQLite `sqlite_master` queries to prevent SQL injection
- ENUM column nullable detection now uses actual schema metadata instead of heuristic rawType check
- PostgreSQL primary key modification now queries the actual constraint name from `pg_constraint` instead of assuming the `{table}_pkey` naming convention, supporting tables with custom constraint names
- Align Xcode `SWIFT_VERSION` build setting from 5.0 to 5.9 to match `.swiftformat` target version

## [0.2.0] - 2026-02-11

### Added

- AI chat panel — right-side panel for AI-assisted SQL queries with multi-provider support (Claude, OpenAI, OpenRouter, Ollama, custom endpoints)
- AI provider settings — configure multiple AI providers in Settings > AI with API key management (Keychain), endpoint configuration, model selection, and connection testing
- AI feature routing — map AI features (Chat, Explain Query, Fix Error, Inline Suggestions) to specific providers and models
- AI schema context — automatically includes database schema, current query, and query results in AI conversations for context-aware assistance
- AI chat code blocks — SQL code blocks in AI responses include Copy and Insert to Editor buttons
- Per-connection AI policy — control AI access per connection (Always Allow, Ask Each Time, Never) in the connection form
- Toggle AI Chat keyboard shortcut (`⌘⇧L`) and toolbar button

- SSL/TLS connection support for MySQL/MariaDB and PostgreSQL with configurable modes (Disabled, Preferred, Required, Verify CA, Verify Identity) and certificate file paths
- RFC 4180-compliant CSV parser for clipboard paste with auto-detection of CSV vs TSV format
- Explain Query button in SQL editor toolbar and menu item (⌥⌘E) for viewing execution plans
- Connection switcher popover for quick switching between active/saved connections from the toolbar
- Date/time picker popover for editing date, datetime, timestamp, and time columns in the data grid
- Read-only connection mode with toggle in connection form, toolbar badge, and UI-level enforcement (disables editing, row operations, and save changes)
- Configurable query execution timeout in Settings > General (default 60s, 0 = no limit) with per-driver enforcement via `statement_timeout` (PostgreSQL), `max_execution_time` (MySQL), `max_statement_time` (MariaDB), and `sqlite3_busy_timeout` (SQLite)
- Foreign key lookup dropdown for FK columns in the data grid — shows a searchable popover with values from the referenced table, displaying both the ID and a descriptive display column
- JSON column editor popover for JSON/JSONB columns with pretty-print formatting, compact mode, real-time validation, and explicit save/cancel buttons
- Excel (.xlsx) export format with lightweight pure-Swift OOXML writer — supports shared strings deduplication, bold header rows, numeric type detection, sheet name sanitization, and multi-table export to separate worksheets
- View management: Create View (opens SQL editor with template), Edit View Definition (fetches and opens existing definition), and Drop View from sidebar context menu. Adds `fetchViewDefinition()` to all database drivers (MySQL, PostgreSQL, SQLite)

### Fixed

- Fixed crash on launch on macOS 13 (Ventura) caused by missing Swift runtime symbol
- Fix redo functionality in data grid (Cmd+Shift+Z now works correctly)
- Fix redo stack not being cleared when new changes are made (standard undo/redo behavior)
- Fix `canRedo()` always returning false in data grid coordinator
- Wire undo/redo callbacks directly to data grid for proper responder chain validation
- Fix MariaDB connection error 1193 "Unknown system variable 'max_execution_time'" by using the correct `max_statement_time` variable for MariaDB
- Query timeout errors no longer prevent database connections from being established

### Changed

- Replace all `print()` statements with structured OSLog `Logger` across 25 files for better debugging via Console.app

## [0.1.1] - 2026-02-09

### Added

- AI chat panel — right-side panel for AI-assisted SQL queries with multi-provider support (Claude, OpenAI, OpenRouter, Ollama, custom endpoints)
- AI provider settings — configure multiple AI providers in Settings > AI with API key management (Keychain), endpoint configuration, model selection, and connection testing
- AI feature routing — map AI features (Chat, Explain Query, Fix Error, Inline Suggestions) to specific providers and models
- AI schema context — automatically includes database schema, current query, and query results in AI conversations for context-aware assistance
- AI chat code blocks — SQL code blocks in AI responses include Copy and Insert to Editor buttons
- Per-connection AI policy — control AI access per connection (Always Allow, Ask Each Time, Never) in the connection form
- Toggle AI Chat keyboard shortcut (`⌘⇧L`) and toolbar button

- Auto-update support via Sparkle 2 framework (EdDSA signed)
- "Check for Updates..." menu item in TablePro menu
- Software Update section in Settings > General with auto-check toggle
- CI appcast generation and auto-deploy on tagged releases

- Migrate SQL editor to CodeEditSourceEditor (tree-sitter powered)
- Multi-statement SQL execution support
- "Show Structure" context menu for sidebar tables
- Improved filter panel UI/UX
- SwiftUI EditorTabBar (replacing AppKit NativeTabBarView)
- GPL v3 license

### Fixed

- Fix MySQL 8+ connections failing with `caching_sha2_password` plugin error by rebuilding libmariadb.a with the auth plugin compiled statically
- Fix Delete key on data grid row from marking table as deleted
- Downgrade all APIs to support macOS 13.5 (Ventura)
- Code review fixes for multi-statement execution

### Changed

- CI release notes now read from CHANGELOG.md instead of auto-generating from commits
- Removed `prepare-libs` CI job to speed up build pipeline (~5 min savings)
- Add SPM Package.resolved for CodeEditSourceEditor dependencies
- Add Claude Code project settings
- Update build/test commands with `-skipPackagePluginValidation`

## [0.1.0] - 2026-02-05

### Initial Public Release

TablePro is a native macOS database client built with SwiftUI and AppKit, designed as a fast, lightweight alternative to TablePlus.

### Features

- **Database Support**
    - MySQL/MariaDB connections
    - PostgreSQL support
    - SQLite database files
    - SSH tunneling for secure remote connections

- **SQL Editor**
    - Syntax highlighting with TreeSitter
    - Intelligent autocomplete for tables, columns, and SQL keywords
    - Multi-tab editing support
    - Query execution with result grid

- **Data Management**
    - Interactive data grid with sorting and filtering
    - Inline editing capabilities
    - Add, edit, and delete rows
    - Pagination for large result sets
    - Export data (CSV, JSON, SQL)

- **Database Explorer**
    - Browse tables, views, and schema
    - View table structure and indexes
    - Quick table information and statistics
    - Search across database objects

- **User Experience**
    - Native macOS design with SwiftUI
    - Dark mode support
    - Customizable keyboard shortcuts
    - Query history tracking
    - Multiple database connections

- **Developer Features**
    - Import/export connection configurations
    - Custom SQL query templates
    - Performance optimized for large datasets

[0.81.0]: https://github.com/TableProApp/TablePro/compare/v0.80.0...v0.81.0
[0.80.0]: https://github.com/TableProApp/TablePro/compare/v0.79.0...v0.80.0
[0.79.0]: https://github.com/TableProApp/TablePro/compare/v0.78.0...v0.79.0
[0.78.0]: https://github.com/TableProApp/TablePro/compare/v0.77.2...v0.78.0
[0.77.2]: https://github.com/TableProApp/TablePro/compare/v0.77.1...v0.77.2
[0.77.1]: https://github.com/TableProApp/TablePro/compare/v0.77.0...v0.77.1
[0.77.0]: https://github.com/TableProApp/TablePro/compare/v0.76.1...v0.77.0
[0.76.1]: https://github.com/TableProApp/TablePro/compare/v0.76.0...v0.76.1
[0.76.0]: https://github.com/TableProApp/TablePro/compare/v0.75.0...v0.76.0
[0.75.0]: https://github.com/TableProApp/TablePro/compare/v0.74.0...v0.75.0
[0.74.0]: https://github.com/TableProApp/TablePro/compare/v0.73.0...v0.74.0
[0.73.0]: https://github.com/TableProApp/TablePro/compare/v0.72.0...v0.73.0
[0.72.0]: https://github.com/TableProApp/TablePro/compare/v0.71.0...v0.72.0
[0.71.0]: https://github.com/TableProApp/TablePro/compare/v0.70.0...v0.71.0
[0.70.0]: https://github.com/TableProApp/TablePro/compare/v0.69.0...v0.70.0
[0.69.0]: https://github.com/TableProApp/TablePro/compare/v0.68.1...v0.69.0
[0.68.1]: https://github.com/TableProApp/TablePro/compare/v0.68.0...v0.68.1
[0.68.0]: https://github.com/TableProApp/TablePro/compare/v0.67.1...v0.68.0
[0.67.1]: https://github.com/TableProApp/TablePro/compare/v0.67.0...v0.67.1
[0.67.0]: https://github.com/TableProApp/TablePro/compare/v0.66.0...v0.67.0
[0.66.0]: https://github.com/TableProApp/TablePro/compare/v0.65.0...v0.66.0
[0.65.0]: https://github.com/TableProApp/TablePro/compare/v0.64.0...v0.65.0
[0.64.0]: https://github.com/TableProApp/TablePro/compare/v0.63.0...v0.64.0
[0.63.0]: https://github.com/TableProApp/TablePro/compare/v0.62.0...v0.63.0
[0.62.0]: https://github.com/TableProApp/TablePro/compare/v0.61.0...v0.62.0
[0.61.0]: https://github.com/TableProApp/TablePro/compare/v0.60.1...v0.61.0
[0.60.1]: https://github.com/TableProApp/TablePro/compare/v0.60.0...v0.60.1
[0.60.0]: https://github.com/TableProApp/TablePro/compare/v0.59.0...v0.60.0
[0.59.0]: https://github.com/TableProApp/TablePro/compare/v0.58.0...v0.59.0
[0.58.0]: https://github.com/TableProApp/TablePro/compare/v0.57.1...v0.58.0
[0.57.1]: https://github.com/TableProApp/TablePro/compare/v0.57.0...v0.57.1
[0.57.0]: https://github.com/TableProApp/TablePro/compare/v0.56.2...v0.57.0
[0.56.2]: https://github.com/TableProApp/TablePro/compare/v0.56.1...v0.56.2
[0.56.1]: https://github.com/TableProApp/TablePro/compare/v0.56.0...v0.56.1
[0.56.0]: https://github.com/TableProApp/TablePro/compare/v0.55.0...v0.56.0
[0.55.0]: https://github.com/TableProApp/TablePro/compare/v0.54.0...v0.55.0
[0.54.0]: https://github.com/TableProApp/TablePro/compare/v0.53.0...v0.54.0
[0.53.0]: https://github.com/TableProApp/TablePro/compare/v0.52.1...v0.53.0
[0.52.1]: https://github.com/TableProApp/TablePro/compare/v0.52.0...v0.52.1
[0.52.0]: https://github.com/TableProApp/TablePro/compare/v0.51.1...v0.52.0
[0.51.1]: https://github.com/TableProApp/TablePro/compare/v0.51.0...v0.51.1
[0.51.0]: https://github.com/TableProApp/TablePro/compare/v0.50.0...v0.51.0
[0.50.0]: https://github.com/TableProApp/TablePro/compare/v0.49.1...v0.50.0
[0.49.1]: https://github.com/TableProApp/TablePro/compare/v0.49.0...v0.49.1
[0.49.0]: https://github.com/TableProApp/TablePro/compare/v0.48.0...v0.49.0
[0.48.0]: https://github.com/TableProApp/TablePro/compare/v0.47.0...v0.48.0
[0.47.0]: https://github.com/TableProApp/TablePro/compare/v0.46.0...v0.47.0
[0.46.0]: https://github.com/TableProApp/TablePro/compare/v0.45.0...v0.46.0
[0.45.0]: https://github.com/TableProApp/TablePro/compare/v0.44.0...v0.45.0
[0.44.0]: https://github.com/TableProApp/TablePro/compare/v0.43.3...v0.44.0
[0.43.3]: https://github.com/TableProApp/TablePro/compare/v0.43.2...v0.43.3
[0.43.2]: https://github.com/TableProApp/TablePro/compare/v0.43.1...v0.43.2
[0.43.1]: https://github.com/TableProApp/TablePro/compare/v0.43.0...v0.43.1
[0.43.0]: https://github.com/TableProApp/TablePro/compare/v0.42.0...v0.43.0
[0.42.0]: https://github.com/TableProApp/TablePro/compare/v0.41.0...v0.42.0
[0.41.0]: https://github.com/TableProApp/TablePro/compare/v0.40.3...v0.41.0
[0.40.3]: https://github.com/TableProApp/TablePro/compare/v0.40.2...v0.40.3
[0.40.2]: https://github.com/TableProApp/TablePro/compare/v0.40.1...v0.40.2
[0.40.1]: https://github.com/TableProApp/TablePro/compare/v0.40.0...v0.40.1
[0.40.0]: https://github.com/TableProApp/TablePro/compare/v0.39.1...v0.40.0
[0.39.1]: https://github.com/TableProApp/TablePro/compare/v0.39.0...v0.39.1
[0.39.0]: https://github.com/TableProApp/TablePro/compare/v0.38.0...v0.39.0
[0.38.0]: https://github.com/TableProApp/TablePro/compare/v0.37.0...v0.38.0
[0.37.0]: https://github.com/TableProApp/TablePro/compare/v0.36.0...v0.37.0
[0.36.0]: https://github.com/TableProApp/TablePro/compare/v0.35.0...v0.36.0
[0.35.0]: https://github.com/TableProApp/TablePro/compare/v0.34.0...v0.35.0
[0.34.0]: https://github.com/TableProApp/TablePro/compare/v0.33.0...v0.34.0
[0.33.0]: https://github.com/TableProApp/TablePro/compare/v0.32.1...v0.33.0
[0.32.1]: https://github.com/TableProApp/TablePro/compare/v0.32.0...v0.32.1
[0.32.0]: https://github.com/TableProApp/TablePro/compare/v0.31.5...v0.32.0
[0.31.5]: https://github.com/TableProApp/TablePro/compare/v0.31.4...v0.31.5
[0.31.4]: https://github.com/TableProApp/TablePro/compare/v0.31.3...v0.31.4
[0.31.3]: https://github.com/TableProApp/TablePro/compare/v0.31.2...v0.31.3
[0.31.2]: https://github.com/TableProApp/TablePro/compare/v0.31.1...v0.31.2
[0.31.1]: https://github.com/TableProApp/TablePro/compare/v0.31.0...v0.31.1
[0.31.0]: https://github.com/TableProApp/TablePro/compare/v0.30.1...v0.31.0
[0.30.1]: https://github.com/TableProApp/TablePro/compare/v0.30.0...v0.30.1
[0.30.0]: https://github.com/TableProApp/TablePro/compare/v0.29.0...v0.30.0
[0.29.0]: https://github.com/TableProApp/TablePro/compare/v0.28.0...v0.29.0
[0.28.0]: https://github.com/TableProApp/TablePro/compare/v0.27.5...v0.28.0
[0.27.5]: https://github.com/TableProApp/TablePro/compare/v0.27.4...v0.27.5
[0.27.4]: https://github.com/TableProApp/TablePro/compare/v0.27.3...v0.27.4
[0.27.3]: https://github.com/TableProApp/TablePro/compare/v0.27.2...v0.27.3
[0.27.2]: https://github.com/TableProApp/TablePro/compare/v0.27.1...v0.27.2
[0.27.1]: https://github.com/TableProApp/TablePro/compare/v0.27.0...v0.27.1
[0.27.0]: https://github.com/TableProApp/TablePro/compare/v0.26.0...v0.27.0
[0.26.0]: https://github.com/TableProApp/TablePro/compare/v0.25.0...v0.26.0
[0.25.0]: https://github.com/TableProApp/TablePro/compare/v0.24.2...v0.25.0
[0.24.2]: https://github.com/TableProApp/TablePro/compare/v0.24.1...v0.24.2
[0.24.1]: https://github.com/TableProApp/TablePro/compare/v0.24.0...v0.24.1
[0.24.0]: https://github.com/TableProApp/TablePro/compare/v0.23.2...v0.24.0
[0.23.2]: https://github.com/TableProApp/TablePro/compare/v0.23.1...v0.23.2
[0.23.1]: https://github.com/TableProApp/TablePro/compare/v0.23.0...v0.23.1
[0.23.0]: https://github.com/TableProApp/TablePro/compare/v0.22.1...v0.23.0
[0.22.1]: https://github.com/TableProApp/TablePro/compare/v0.22.0...v0.22.1
[0.22.0]: https://github.com/TableProApp/TablePro/compare/v0.21.0...v0.22.0
[0.21.0]: https://github.com/TableProApp/TablePro/compare/v0.20.4...v0.21.0
[0.20.4]: https://github.com/TableProApp/TablePro/compare/v0.20.3...v0.20.4
[0.20.3]: https://github.com/TableProApp/TablePro/compare/v0.20.2...v0.20.3
[0.20.2]: https://github.com/TableProApp/TablePro/compare/v0.20.1...v0.20.2
[0.20.1]: https://github.com/TableProApp/TablePro/compare/v0.20.0...v0.20.1
[0.20.0]: https://github.com/TableProApp/TablePro/compare/v0.19.1...v0.20.0
[0.19.1]: https://github.com/TableProApp/TablePro/compare/v0.19.0...v0.19.1
[0.19.0]: https://github.com/TableProApp/TablePro/compare/v0.18.1...v0.19.0
[0.18.1]: https://github.com/TableProApp/TablePro/compare/v0.18.0...v0.18.1
[0.18.0]: https://github.com/TableProApp/TablePro/compare/v0.17.0...v0.18.0
[0.17.0]: https://github.com/TableProApp/TablePro/compare/v0.16.1...v0.17.0
[0.16.1]: https://github.com/TableProApp/TablePro/compare/v0.16.0...v0.16.1
[0.16.0]: https://github.com/TableProApp/TablePro/compare/v0.15.0...v0.16.0
[0.15.0]: https://github.com/TableProApp/TablePro/compare/v0.14.1...v0.15.0
[0.14.1]: https://github.com/TableProApp/TablePro/compare/v0.14.0...v0.14.1
[0.14.0]: https://github.com/TableProApp/TablePro/compare/v0.13.0...v0.14.0
[0.13.0]: https://github.com/TableProApp/TablePro/compare/v0.12.0...v0.13.0
[0.12.0]: https://github.com/TableProApp/TablePro/compare/v0.11.1...v0.12.0
[0.11.1]: https://github.com/TableProApp/TablePro/compare/v0.11.0...v0.11.1
[0.11.0]: https://github.com/TableProApp/TablePro/compare/v0.10.0...v0.11.0
[0.10.0]: https://github.com/TableProApp/TablePro/compare/v0.9.2...v0.10.0
[0.9.2]: https://github.com/TableProApp/TablePro/compare/v0.9.1...v0.9.2
[0.9.1]: https://github.com/TableProApp/TablePro/compare/v0.9.0...v0.9.1
[0.9.0]: https://github.com/TableProApp/TablePro/compare/v0.8.0...v0.9.0
[0.8.0]: https://github.com/TableProApp/TablePro/compare/v0.7.0...v0.8.0
[0.7.0]: https://github.com/TableProApp/TablePro/compare/v0.6.4...v0.7.0
[0.6.4]: https://github.com/TableProApp/TablePro/compare/v0.6.3...v0.6.4
[0.6.3]: https://github.com/TableProApp/TablePro/compare/v0.6.2...v0.6.3
[0.6.2]: https://github.com/TableProApp/TablePro/compare/v0.6.1...v0.6.2
[0.6.1]: https://github.com/TableProApp/TablePro/compare/v0.6.0...v0.6.1
[0.6.0]: https://github.com/TableProApp/TablePro/compare/v0.5.0...v0.6.0
[0.5.0]: https://github.com/TableProApp/TablePro/compare/v0.4.0...v0.5.0
[0.4.0]: https://github.com/TableProApp/TablePro/compare/v0.3.2...v0.4.0
[0.3.2]: https://github.com/TableProApp/TablePro/compare/v0.3.1...v0.3.2
[0.3.1]: https://github.com/TableProApp/TablePro/compare/v0.3.0...v0.3.1
[0.3.0]: https://github.com/TableProApp/TablePro/compare/v0.2.0...v0.3.0
[0.2.0]: https://github.com/TableProApp/TablePro/compare/v0.1.1...v0.2.0
[0.1.1]: https://github.com/TableProApp/TablePro/compare/v0.1.0...v0.1.1
[0.1.0]: https://github.com/TableProApp/TablePro/releases/tag/v0.1.0
