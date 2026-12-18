# Roadmap

The work that makes the Linux and Windows apps complete daily-use clients, the core work under them, and the sync service and features every platform still lacks. The bar is the macOS app plus what the market expects from a daily-use client.

Written 2026-11-11 against main `8581bd6c7`, from code inventories of the macOS, Linux and Windows apps and the Rust core, and a survey of 20 other clients ([Sources](#sources)). Reconciled on 2026-11-14 against main `8758a2b56`. The maintainer's answers of 2026-11-13 are under [Decisions](#decisions). What the Linux app does today is in [linux/docs/features.md](linux/docs/features.md).

## How to track

- Tick a box when its PR merges and write the PR after it: `- [x] Windows: #4321`.
- A partial PR leaves the box open and adds `partly #4321: <what is left>`.
- IDs never change. A new item goes at the end of its section with the next free number.
- Tier, from the survey: **CORE** every daily user expects it, **STD** most serious clients have it, **ADV** a pro-tier differentiator.
- `macOS: yes` means the macOS app has it; its code and docs are the reference. `paid` means it is a paid feature there.
- `needs C-07` names a core item that lands first.
- A `server` box is work in tablepro-cloud, outside this repository.
- Recount the progress table:

```sh
awk '/^## /{p=$0} /^ *- \[[ x]\]/{t[p]++} /^ *- \[x\]/{d[p]++} END{for(k in t) print d[k]+0"/"t[k]"  "k}' ROADMAP.md
```

## Order

1. Linux 0.1.0: the Linux items of Phase 0. Released 2026-12-15.
2. Phase 1, then Windows: the Windows items of Phase 0 and every CORE item of Phase 2, then the first public Windows release (D-04).
3. Phases 3 to 8, by tier and demand.
4. Android (Phase 9): its own lane, a fast-follow after Linux 0.1.0 and the first public Windows release (D-07).

Phase 7 runs now as its own lane, ahead of this order (D-06).

## Progress

| Section | Boxes | Done |
|---|---|---|
| Phase 0: Release blockers | 16 | 9 |
| Phase 1: Core enablers | 23 | 15 |
| Phase 2: Windows daily use | 62 | 61 |
| Phase 3: Standard features both apps lack | 118 | 4 |
| Phase 4: Advanced tier | 57 | 0 |
| Phase 5: Engines | 27 | 0 |
| Phase 6: Quality bars | 8 | 3 |
| Phase 7: Sync and teams | 30 | 2 |
| Phase 8: Beyond the market | 40 | 0 |
| Phase 9: Android app | 70 | 0 |
| Total | 451 | 94 |

## Where each app stands

**macOS**, the reference: 48 engine types (5 bundled driver plugins, 31 in the registry), and every survey tier up to ADV. Compare & Sync, Server Dashboard, Table Health, Query Insights, Data Rewind, EXPLAIN diagrams, charts, map mode, routine debugger, users and roles, backup and restore, an agent-mode AI with 15 providers, an MCP server with 47 tools, iCloud sync and Team features.

**iOS** (iPhone and iPad), 1.2.0: a native SwiftUI app with 14 engines compiled in, the mobile reference for Android. Has the connection library (groups, tags, favourites, projects, colours and icons), SSH with jump hosts, key and TOTP auth and a followed Mac SSH profile, TLS with PKCS#12, cloud IAM sign-in (RDS, Cloud SQL, Entra ID, AWS SSO), Safe Mode, an Environment label, paging and per-column filters, foreign-key navigation, value viewers, row edit, insert and delete, a touch SQL editor with completion, history and saved queries in folders, a read-only structure view, export to 6 formats and CSV, JSON, XLSX and SQL import with background transfer, iCloud sync including passwords, account and company sign-in, a widget, Live Activities, App Intents and five localizations. Missing: AI, the TablePro sync service and Team, a formatter, find and replace, a table designer, type editors, undo, query-result editing, raw-WHERE and cell filters, routine, trigger and sequence browsing, and Cassandra and other cloud engines.

**Linux**, 0.1.0: 9 engines from the core. Covers most of the CORE tier: connections with SSH, TLS and sockets, filters, editing with undo, completion, formatter, snippets, Vim, history, saved queries, structure editing, ER diagram, 7 export formats, dump and SQL import, AI chat, MCP with 11 tools and client setup, a CLI, share links. Missing: all of admin and monitoring, query parameters, drawn plans, charts, schema compare, data transfer, backup through native tools, SOCKS, cloud IAM, users and roles, view and routine editing, the 10 paid features.

**Windows**, unreleased: 10 engines through the FFI (SAP HANA added). Has the full CORE tier of Phase 2: the connection library (groups, tags, favourites, colours, projects, connect timeout, jump hosts), in-process SSH, TLS with remedies, paging, sort and filters, a row estimate before an optional count, table-row editing with undo and SQL review, the table designer, read-only structure and routine, trigger and sequence definitions, export to 8 formats (CSV with options, JSON, JSON Lines, XLSX, SQL INSERT, Markdown, HTML, XML) with progress and Stop, CSV import, SQL dump and SQL file import, filters kept per table and by a cell, create and drop of databases and schemas, Truncate and Drop held until Save, query history with search and pins, saved queries in folders with snippets, completion, formatter, a script runner with error policies, copy as CSV, TSV, JSON, Markdown, INSERT and IN clause, paste rows, find in grid and highlight rules, Open Quickly with past queries and commands, value viewers, FK navigation, a production cue, database switchers, a Direct2D editor with highlighting, multiple cursors, find and replace and .sql files, run statement, selection or script with transactions, Vim mode, code folding, ER diagrams with pan, zoom, drag and export, Redis key tabs, Cassandra paging, Safe Mode (3 levels), tab tear-out, session restore with pending edits, AI chat and agent mode with tool cards, MCP server with 11 tools, account sign-in with company servers, TablePro Sync with Team Library, managed policy with ADMX, share links, terminal tabs, server processes, server variables, maintenance operations, per-shortcut rebinding, a command palette, and an MSIX build whose release dry run passes. Missing from the STD tier: `tablepro://` links (partly done), localization beyond English.

**Android**, unreleased: nothing built yet. It will be native Kotlin and Jetpack Compose on the shared Rust core through Kotlin FFI bindings, at the iPhone and iPad app's bar in a mobile shape ([Phase 9](#phase-9-android-app)), so it builds on the same FFI surface as Linux and Windows rather than the iOS app's Swift path.

**Core**: the FFI exposes filters, table structure and object definitions, export (with CSV options), query history, saved queries with keywords and snippets, the account, share links, `ddl` drafts and plans, `import`, `dump`, `ai` with tool calling, `mcp`, `cli`, `foreign-import`, the formatter, completion, the script runner, the PK-keyed change tracker with undo, highlight rules, find in grid, Open Quickly, ER layout and the terminal engine. The copy renderer, display text and some export sinks still sit in `linux/crates/app`, GTK-free; Phase 1 moves them down.

## What the market expects

- Top reasons users pick or leave a client: startup speed and memory, price model, engine breadth, native feel and dark mode, stability on big tables, OS availability, editor smarts, abandoned tools, trust (no forced AI, no required login), guards against production mistakes.
- Native on all three OSes is rare: most cross-platform clients are JVM (DataGrip, DBeaver, DbVisualizer) or Electron (Beekeeper, DbGate, Antares).
- Safe Mode is a stated reason to pick TablePlus. TablePro has it on every platform.
- Moving into STD during 2025-2026: an MCP server, AI with per-action consent, cloud IAM sign-in, a command palette, visual EXPLAIN, schema compare.
- Azure Data Studio retired on 2026-02-28. SQL notebooks now live only in the VS Code mssql extension.

## Principles

- Core first: logic both apps need lands in a core crate and the FFI before a Windows UI uses it. A Linux move keeps Linux's behavior and switches Linux to the core version in the same PR.
- Native UI per platform (`AGENTS.md`), no shared UI layer. Android is Kotlin and Jetpack Compose on the core through Kotlin FFI bindings, as Linux and Windows build on it.
- Linux and Windows link their drivers at compile time for good ([core ADR 0025](core/docs/decisions/0025-linux-and-windows-link-their-drivers.md)); iOS and Android link theirs in too. Oracle is blocked on a client library.
- One license and one feature gate on every platform: what is paid on macOS is paid on Linux, Windows and Android (D-02).
- A new question that would reverse a decision goes under [Decisions](#decisions) as the next D item, and waits for the maintainer.

## Phase 0: Release blockers

### Windows first public release

- [x] **R-01** RUSTSEC-2026-0459 (bundled SQLite before 3.54.0): `deny.toml` blocks a Windows release until sqlx allows libsqlite3-sys 0.39 and the pin is raised (#4166): #4371
- [ ] **R-02** Maintainer setup, `windows/RELEASING.md` steps 1-6: tag rulesets, Artifact Signing with a Public Trust profile, the OIDC app registration, the `windows-release` secrets, `WINDOWS_SIGNING_*` and `WINDOWS_PUBLISHER` (permanent after the first release), the `windows-winget` environment
- [x] **R-03** Dry run of `release-windows.yml` from main: the x64 and Arm64 packages, the bundle, install-and-start tests and winget validation, unsigned (ADR 0005): [run 43164825446](https://github.com/TableProApp/TablePro/actions/runs/43164825446)
- [ ] **R-04** Real hardware: Windows 10 build 17763, Native AOT, Mica on a GPU, TabView in the title bar on Windows 10, loading from a signed MSIX (ADR 0001, 0004)
- [x] **R-05** Drop the Windows App SDK metapackage (41.8 MB of unused ONNX and DirectML per architecture): the app takes the WinUI component and prunes the metapackage the Community Toolkit names (ADR 0005): #4232
- [x] **R-06** Updates: an App Installer file or the Store, an in-app update check, stable and beta channels: #4361
- [x] **R-07** Live-server Windows tests for the 7 engines no Windows suite connects to: MySQL, SQL Server, DuckDB, ClickHouse, Cassandra, MongoDB, Redis: #4321
- [ ] **R-08** Windows user guide on docs.tablepro.app and the download page
- [ ] **R-09** First `windows-v0.1.0` tag, once the rest of Phase 0 and every CORE item in Phase 2 are done; no public build before it (D-04)

### Linux 0.1.0

- [x] **R-10** [Release criterion](linux/docs/releasing.md#release-criteria) 8: the manual pass with Orca, the keyboard alone, High Contrast, 1.5x text and a right-to-left locale: done by the maintainer, 2026-12-15
- [x] **R-11** Release criterion 10: a dated week of daily use: done by the maintainer, 2026-12-15
- [x] **R-12** Bring [linux/docs/features.md](linux/docs/features.md) up to date: about 40 features from #4108 to #4159, #4145 and #4147 are missing, and the Saved queries, Sidebar, Preferences, Connections import, MCP Tools and Copy rows are stale: #4281
- [x] **R-13** The display-scale pass on a real GPU and a HiDPI screen, and a hand install on Ubuntu 26.04: done by the maintainer, 2026-12-15
- [ ] **R-14** Not a 0.1.0 blocker: #4099 (KDE Wallet prompt opens behind the window) and #4101 (`flatpak list` shows "Usage data") are fixed upstream in [xdg-desktop-portal#2203](https://github.com/flatpak/xdg-desktop-portal/pull/2203) and [flatpak#6965](https://github.com/flatpak/flatpak/pull/6965), in no release yet, and are known issues in 0.1.0's notes. Once an xdg-desktop-portal release has #2203, pass `parent_window` and `activation_token` to RetrieveSecret; ksecretd's side is [KDE bug 528518](https://bugs.kde.org/show_bug.cgi?id=528518)
- [ ] **R-15** After 0.1.0: the Flathub manifest and exception request, by the maintainer, under [Flathub's requirements](linux/docs/decisions/0041-beta-repositories-and-release-packages.md#context) (#3640)
- [ ] **R-16** After 0.1.0: an AUR PKGBUILD, kept by the community (#3639)

## Phase 1: Core enablers

Each item ends in an FFI surface Windows needs. Linux paths are under `linux/crates/app/src/`.

- [x] **C-01** Filters through the FFI: table pages and counts take a filter, and `filter_choices` gives each column's operators: #4213
- [ ] **C-02** Export through the FFI: `core::export` encoders (CSV, TSV, JSON, JSON Lines, HTML, Markdown, SQL INSERT, XML, XLSX) as a streaming job with progress and Stop; the sinks and ledger in `ui/export/` move down · partly #4213, JSON Lines by #5065, CSV options through the FFI by #5068: TSV, progress and the move of the sinks and ledger are left
- [ ] **C-03** CSV import and pasted rows through the FFI: `core::import::{csv_import, plan_import, PastedRows}` · partly #4288: `PastedRows` stays off the FFI until C-10 ([core ADR 0030](core/docs/decisions/0030-storage-import-and-library-through-the-ffi.md))
- [ ] **C-04** SQL dump and SQL file import through the FFI: `core::dump`, `SqlFileReader`, with the orchestration in `ui/export/dump_job.rs` and `services/import_file.rs` moved down
- [ ] **C-05** Structure through the FFI: the table definition (columns, indexes, keys, comments), CREATE statements, `core::ddl` drafts, `diff_table`, plans and catalog operations (core ADR 0013); the logic in `services/pending_structure.rs` moves down · partly #4213: `core::ddl` drafts, `diff_table`, plans, catalog operations and the move of `services/pending_structure.rs` are left
- [x] **C-06** Storage through the FFI: `QueryHistory` (FTS5, retention, export), `SavedQueries` with folders and keywords, `Favourites`, `DraftStore` (deferred by core ADR 0017): #4213, #4288. `DraftStore` stays off the FFI, since Windows keeps tab text in its session file ([core ADR 0030](core/docs/decisions/0030-storage-import-and-library-through-the-ffi.md))
- [ ] **C-07** SQL formatter into core: `ui/editor/format_plan.rs` and `significant_tokens.rs` · partly #4401: the Linux app still uses its own copy; it moves onto the core one after its 0.1.0 tag
- [ ] **C-08** Completion context into core: `completion/completion_scope.rs`, `catalog_read.rs` and the fuzzy ranking; proposal objects stay per app · partly #4401: the Linux app still uses its own copy; it moves onto the core one after its 0.1.0 tag
- [x] **C-09** Script runner into core: `script_runner.rs` and `run_log.rs` with `BatchErrorPolicy` (the FFI's `QueryEditor::run` takes one statement or one `GO` batch): #4656
- [x] **C-10** Pending row edits keyed by primary key into core: `services/change_tracker.rs` and `undo_op.rs`, so edits survive sort, filter and paging and undo is shared; replaces the position-keyed FFI `TableEditor` and Windows `UndoHistory.cs`: #4650
- [ ] **C-11** Copy and display text into core: `ui/clipboard/copy_renderer.rs`, `services/grid/display_text.rs`, `date_display.rs`, `hex_dump.rs`, `ui/format/thousands.rs`
- [x] **C-12** Grid helpers into core: highlight rules (`services/grid/highlight.rs` and `persistence/highlight_rules_store.rs`) and find in grid (`find_matches.rs`): #4984
- [x] **C-13** Open Quickly matching and index into core: `ui/quick_open/{matching,search_index}.rs`: #4990
- [x] **C-14** ER diagram model, layout and scene into core: `ui/diagram/{layout,model,scene}.rs`; drawing and export stay per app: #4999
- [x] **C-15** Snippets in a neutral format: `builtin_snippets` is written in GtkSourceView syntax today; core keeps a neutral form and each app converts: #5074
- [x] **C-16** Foreign import through the FFI: a Windows `ForeignHost` and `ForeignAppDirs`, passwords into Credential Manager, DPAPI-held passwords read (core ADR 0008): #4320
- [x] **C-17** AI through the FFI: providers, prompts, schema context, streamed replies: #4319
- [x] **C-18** MCP server through the FFI, with a Windows host: #4326
- [x] **C-19** Account through the FFI: the Windows `AppClient`, registered with tablepro-cloud, and the entitlement gate that every paid feature on Windows needs (core ADR 0016 and 0026, D-02): #4253
- [x] **C-20** CLI on Windows: a `Host`, MCP dispatch, peer verification on the pipe, PowerShell completion (core ADR 0018): #4326
- [x] **C-21** Query-result editing through the FFI (core ADR 0015, after ADR 0019): #4320
- [x] **C-22** Connection library through the FFI: export to JSON, duplicate with secrets: #4288
- [ ] **C-23** uniffi 0.32 once uniffi-bindgen-cs supports it (issue #183, core ADR 0002)

## Phase 2: Windows daily use

The first public Windows release waits for every CORE item here and the Windows items of Phase 0 (D-04).

### Connections

- [x] **W-01** Duplicate a connection with its secrets · CORE · needs C-22: #4288
- [x] **W-02** Export the connections file (no secrets); import of TablePro's file exists · STD · needs C-22: #4288
- [x] **W-03** Paste a URL on the Connections page to start a connection (today only in the engine chooser) · STD: #4318
- [x] **W-04** Jump hosts in the SSH section; the core and the FFI record carry them · STD: #4318
- [x] **W-05** Connect timeout field · STD: #4986
- [x] **W-06** Group colour (the record has `Color`) · STD: #4318
- [x] **W-07** Import from TablePlus, DBeaver, DataGrip, Beekeeper, Navicat and DBX · STD · needs C-16: #4320
- [x] **W-08** Production cue: the connection colour on the tab strip, title bar and toolbar, and an environment label · CORE: #4285

### Sidebar

- [x] **W-09** Object context menu: Open, Open in New Tab, Copy Name, Show CREATE, Truncate, Drop, through Safe Mode · CORE · needs C-05: #4213, #4304, #4986
- [x] **W-10** Create and drop databases and schemas · CORE · needs C-05: #4304
- [x] **W-11** Database switcher per connection and per query tab · CORE · #4285, #4369
- [x] **W-12** Open a routine, trigger or sequence: its definition read-only, with Copy and Open in Editor · STD: #4213
- [x] **W-13** Columns, indexes and keys under a table node · STD · needs C-05: #4986
- [x] **W-14** Table info: rows, size, comment · STD: #4318

### Grid

- [x] **W-15** Filters: per-column operators, raw WHERE, match any or all, kept per table · CORE · needs C-01: #4213, #4304
- [x] **W-16** Filter by a cell's value, or exclude it · CORE · needs C-01: #4304
- [x] **W-17** Value viewers for long text, JSON, binary (hex) and images; a tooltip on a cut cell · CORE: #4282
- [x] **W-18** Row details pane with editing · STD: #4318
- [x] **W-19** Follow a foreign key to the referenced row, and show referencing rows · CORE: #4282
- [x] **W-20** Copy as CSV or TSV with headers, JSON, Markdown, INSERT, IN clause · CORE · needs C-11: #4980
- [x] **W-21** Reorder, hide and freeze columns, kept per table (the control has frozen columns) · STD: #4318
- [x] **W-22** Context menu on query-result grids · CORE: #4253, #4282, Copy As #4980. Filter by value waits on W-16
- [x] **W-23** Selection summary: count, sum, average, min, max · STD: #4318
- [x] **W-24** Find in the grid · STD · needs C-12: #4984
- [x] **W-25** Grid display settings: NULL text, date format, grid font, row height, stripes · STD · needs C-11: #4989
- [x] **W-26** Highlight rules · ADV · needs C-12: #4984

### Editing

- [x] **W-27** Undo and redo of pending edits · CORE · needs C-10: #4650
- [x] **W-28** Paste rows from the clipboard · STD · needs C-03, C-10: #4980
- [x] **W-29** Edit query results that read one keyed table · STD · needs C-21 (#4275): #4320
- [x] **W-30** Type editors: date and time picker, enum menu, JSON check, boolean toggle · STD: #4325

### SQL editor

- [x] **W-31** Completion: tables, columns, aliases, schemas, functions, keywords · CORE · needs C-08 (#4275): #4401
- [x] **W-32** Formatter · CORE · needs C-07: #4401
- [x] **W-33** Replace, and regular expressions in Find · CORE: #4285
- [x] **W-34** Open and save .sql files, drop a file on the editor, recent files · CORE: #4285
- [x] **W-35** Query history with search, pins and retention · CORE · needs C-06: #4213, #4285, #4288
- [x] **W-36** Saved queries in folders · CORE · needs C-06: #4288
- [x] **W-37** Snippets with tab stops · STD · needs C-15: #5074
- [x] **W-38** Run a whole script with an error policy, one entry per result · CORE · needs C-09: #4970
- [x] **W-39** Word wrap, bracket matching, the current-statement band, Go to Error · STD: #4324
- [x] **W-40** Vim mode · STD: #4338
- [x] **W-41** Code folding · STD: #4324

### Structure

- [x] **W-42** Structure view: columns, indexes, foreign keys, comments, the CREATE statement · CORE · needs C-05: #4213
- [x] **W-43** Table designer: create and alter columns, indexes and foreign keys, with the SQL reviewed · CORE · needs C-05: #4969
- [x] **W-44** ER diagram · STD · needs C-14: #5073

### Import and export

- [x] **W-45** Export a table or a result to CSV, JSON, XLSX, SQL INSERT, Markdown, HTML and XML, with progress and Stop · CORE · needs C-02: #4213, #4304
- [x] **W-46** CSV import into a table with a column mapping · CORE · needs C-03: #4288
- [x] **W-47** Import SQL File and Export Database · CORE · needs C-04: #4979

### NoSQL

- [x] **W-48** Redis key tab: the value by type, length, TTL, Load More (opening a key does nothing today) · CORE: #4285
- [x] **W-49** MongoDB: documents as JSON with a tree view · STD: #4325
- [x] **W-50** Cassandra paging past the first page (the FFI refuses offsets; page by paging state) · CORE: #4285

### Workspace

- [x] **W-51** Open Quickly: objects, saved and past queries, commands · STD · needs C-13: #4990
- [x] **W-52** Settings: editor font family, grid font, NULL display, history, AI and MCP pages · CORE · #4285, #4319, #4326
- [x] **W-53** A toast when a long query finishes in a background tab · STD: #4325
- [x] **W-54** Every string localizable, the editor's menu and find bar included; English only for now · STD · #4362
- [x] **W-55** Editor colour schemes · STD: #4324
- [x] **W-56** Grid accessibility: row header peers, and a workaround for the empty `ColumnHeaders` in Windows App SDK 2.6.4 · CORE: #4282

### AI, MCP, account, integration

- [x] **W-57** AI assistant: providers, chat with schema context, Explain, Review, Optimize, Fix, AI policy per connection · STD · needs C-17: #4319
- [x] **W-58** MCP server with an External Clients level per connection · ADV · #4326
- [x] **W-59** Account page, license ask, and the paid-feature gate on the macOS license (D-02) · STD · needs C-19 · #4253, #4370
- [ ] **W-60** `tablepro://` and database URL links · STD · partly #4253, #4325, #4360: `tablepro://import` needs the core connection record to carry every macOS field, which changes `linux/` and waits on Linux 0.1.0; `integrations/pair` waits on A-09; matching a database URL to a saved connection waits on that logic moving into the core
- [x] **W-61** File associations for .sql, SQLite and DuckDB files · STD: #4325
- [x] **W-62** Launch arguments and the `tablepro` CLI (the execution alias reads only a share link today) · STD · #4325, #4326

## Phase 3: Standard features both apps lack

The Windows box assumes its Phase 2 base. Linux-only items have no Windows box.

### Connections

- **S-01** SOCKS5 and HTTP proxy with remote DNS · STD · macOS: yes
  - [ ] core: a `TransportKind` beside DirectTcp, SshForward and LocalSocket
  - [ ] Linux
  - [ ] Windows
- **S-02** Cloud IAM sign-in: AWS RDS and Aurora tokens, Google Cloud SQL IAM · STD · macOS: yes
  - [ ] core: an `AuthMode` beside Password and Kerberos
  - [ ] Linux
  - [ ] Windows
- **S-03** Microsoft Entra ID for SQL Server (core ADR 0005) · STD · macOS: yes
  - [ ] core
  - [ ] Linux
  - [ ] Windows
- **S-04** Startup SQL per connection · STD · macOS: yes
  - [ ] core
  - [ ] Linux
  - [ ] Windows
- **S-05** Password from a command, an environment variable or a file; 1Password, Vault and AWS Secrets Manager after · ADV · macOS: yes
  - [ ] core
  - [ ] Linux
  - [ ] Windows
- **S-06** Reusable SSH profiles · STD · macOS: yes
  - [ ] core
  - [ ] Linux
  - [ ] Windows
- **S-07** Encrypted connection export with secrets · STD · macOS: paid
  - [ ] core
  - [ ] Linux
  - [ ] Windows
- **S-08** Kerberos for PostgreSQL and MySQL; an SPN override for SQL Server outside the client's realm (a tiberius change) · ADV · macOS: yes
  - [ ] core
  - [ ] Linux
  - [ ] Windows
- **S-09** Pre-connect and post-disconnect scripts; a tunnel command (kubectl port-forward, AWS SSM) · ADV · macOS: yes
  - [ ] core
  - [ ] Linux
  - [ ] Windows

### Grid and editing

- **S-10** Saved filter presets and a default filter per table · STD · macOS: yes
  - [ ] core
  - [ ] Linux
  - [ ] Windows
- **S-11** Foreign key value picker in the cell editor · STD · macOS: yes
  - [ ] Linux
  - [ ] Windows
- **S-12** Edit binary values from and to a file; array and spatial values · STD · macOS: yes
  - [ ] core
  - [ ] Linux
  - [ ] Windows
- **S-13** A clock in the grid's cell editor (Row Details has one) · STD
  - [ ] Linux
- **S-14** Display As: UUID forms, Unix timestamps, JSON inside text; MessagePack, Protobuf and PHP after · ADV · macOS: yes
  - [ ] core
  - [ ] Linux
  - [ ] Windows
- **S-15** Search a value across every table · ADV · macOS: yes
  - [ ] core
  - [ ] Linux
  - [ ] Windows

### SQL editor

- **S-16** Query parameters (`:name`, `?`) with a prompt, LIKE and IN expansion · STD · macOS: yes
  - [ ] core: parameter scan in `sql_syntax`, binding per driver
  - [ ] Linux
  - [ ] Windows
- **S-17** EXPLAIN as a tree and a diagram, with EXPLAIN ANALYZE where the engine has it · STD · macOS: yes (#3655)
  - [ ] core: a plan model parsed per engine
  - [ ] Linux
  - [ ] Windows
- **S-18** Result tabs: keep earlier results, pin one, compare two · STD · macOS: yes
  - [ ] Linux
  - [ ] Windows
- **S-19** Split editor or tab groups · STD · macOS: no (#4276)
  - [ ] Linux
  - [ ] Windows
- **S-20** Inline diagnostics: syntax errors, unknown tables and columns · ADV · macOS: partly
  - [ ] core
  - [ ] Linux
  - [ ] Windows
- **S-21** Shortcut customization with conflicts and reset · STD · macOS: yes
  - [ ] Linux
  - [ ] Windows
- **S-22** Commands in Open Quickly (Linux finds objects and queries only) · STD · macOS: partly
  - [ ] Linux

### Structure and objects

- **S-23** Create and edit views, routines and triggers; refresh materialized views · STD · macOS: yes
  - [ ] core
  - [ ] Linux
  - [ ] Windows
- **S-24** Check constraints and partitions in the structure tab · STD · macOS: partly
  - [ ] core
  - [ ] Linux
  - [ ] Windows
- **S-25** Drag to reorder columns, with the ALTER previewed · STD
  - [ ] Linux
  - [ ] Windows
- **S-26** Users, roles and privileges for MySQL, MariaDB, PostgreSQL and SQL Server · STD · macOS: yes
  - [ ] core
  - [ ] Linux
  - [ ] Windows
- **S-27** PostgreSQL enum, composite and domain types; extensions · STD · macOS: yes
  - [ ] core
  - [ ] Linux
  - [ ] Windows
- **S-28** Rename and drop views, routines and triggers from the sidebar; Copy Name · CORE
  - [ ] Linux

### Admin

- **S-29** Process list with cancel and terminate · STD · macOS: yes
  - [x] core
  - [ ] Linux
  - [x] Windows
- **S-30** Server variables and status · STD · macOS: partly
  - [x] core
  - [ ] Linux
  - [x] Windows
- **S-31** Maintenance: VACUUM, ANALYZE, REINDEX, OPTIMIZE, CHECK, REPAIR, SQLite integrity check · STD · macOS: yes
  - [ ] core
  - [ ] Linux
  - [ ] Windows

### Import, export, transfer

- **S-32** Import JSON, JSON Lines and XLSX; CSV into a new table; lift Linux's 64 MiB CSV limit · STD · macOS: yes
  - [ ] core
  - [ ] Linux
  - [ ] Windows
- **S-33** Export Parquet and JSON Lines files · STD · macOS: yes
  - [ ] core
  - [ ] Linux
  - [ ] Windows
- **S-34** Copy rows to another connection with a column mapping · STD · macOS: yes
  - [ ] core
  - [ ] Linux
  - [ ] Windows
- **S-35** Backup and restore through the engines' tools (pg_dump and pg_restore, mysqldump, mongodump). Flatpak needs `flatpak-spawn --host` or bundled tools; MSIX needs them on PATH · STD · macOS: yes (#3654)
  - [ ] core
  - [ ] Linux
  - [ ] Windows
- **S-36** Reusable export presets · STD · macOS: no
  - [ ] core
  - [ ] Linux
  - [ ] Windows

### NoSQL

- **S-37** Redis: edit values and TTL, create, rename and delete keys, a namespace tree · STD · macOS: yes
  - [ ] core: `write_batch` returns `Unsupported(Tables)` today
  - [ ] Linux
  - [ ] Windows
- **S-38** Redis Cluster and Sentinel; Valkey tested · ADV · macOS: yes
  - [ ] core
  - [ ] Linux
  - [ ] Windows
- **S-39** MongoDB: index management, a document tree editor, validation rules · STD · macOS: partly
  - [ ] core
  - [ ] Linux
  - [ ] Windows

### Visualization

- **S-40** Charts from a result: bar, line, area, scatter · STD · macOS: paid
  - [ ] Linux
  - [ ] Windows
- **S-41** Map view for geometry columns · ADV · macOS: yes
  - [ ] core
  - [ ] Linux
  - [ ] Windows

### Workspace

- **S-42** An app theme override and custom themes (Linux follows the system; Windows has Light, Dark, System) · STD · macOS: yes
  - [ ] Linux
  - [ ] Windows
- **S-43** French, Korean, Turkish, Simplified and Traditional Chinese, which macOS ships · STD
  - [ ] Linux
  - [ ] Windows
- **S-44** GNOME Shell search provider for connections · STD
  - [ ] Linux
- **S-45** Every database on the server in the sidebar for PostgreSQL and SQL Server: the connection's own expanded and marked active, others opened on expand, system and template databases hidden behind a filter · STD · macOS: yes (#4261)
  - [ ] Linux
  - [ ] Windows

## Phase 4: Advanced tier

macOS has every item here, most as paid features, and the same license gates them on Linux and Windows (D-02). Linux and Windows have none of them whole; #4211 brought MCP client setup (A-09). A-12 is not taken on Linux and Windows (D-08). Linux's account page lists all 10 paid features as absent.

- **A-01** Compare & Sync: schema diff and row diff between connections, a sync script, saved comparisons · paid (#3656)
  - [ ] core
  - [ ] Linux
  - [ ] Windows
- **A-02** Server Dashboard: sessions, metrics, slow queries, locks and blocking chains, replication status, saved-query tiles (#3657)
  - [ ] core
  - [ ] Linux
  - [ ] Windows
- **A-03** Table Health: bloat, unused and redundant indexes, missing keys, XID age, stale statistics, a fix script
  - [ ] core
  - [ ] Linux
  - [ ] Windows
- **A-04** Query Insights: most run, slowest, got slower, failures · paid
  - [ ] core
  - [ ] Linux
  - [ ] Windows
- **A-05** Data Rewind: restore values from before a save, kept 7 days · paid
  - [ ] core
  - [ ] Linux
  - [ ] Windows
- **A-06** AI agent mode: tool calls with approval, `@` context, slash commands, saved conversations, AI rules per connection
  - [ ] core
  - [ ] Linux
  - [ ] Windows
- **A-07** More AI providers: Gemini, xAI, OpenRouter, Copilot, Bedrock, llama.cpp (Linux has Anthropic, OpenAI and OpenAI-compatible)
  - [ ] core
  - [ ] Linux
  - [ ] Windows
- **A-08** MCP client: the assistant calls outside MCP servers
  - [ ] core
  - [ ] Linux
  - [ ] Windows
- **A-09** MCP server parity: 47 tools, resources, prompts, subscriptions, scoped tokens, pairing, an activity log, client setup snippets (Linux has 11 tools and one token)
  - [ ] core · partly #4211: everything but the client setup catalog is left
  - [ ] Linux · partly #4211: everything but client setup is left
  - [ ] Windows
- **A-10** Linked SQL folders with Git status, commit, pull and push · paid
  - [ ] core
  - [ ] Linux
  - [ ] Windows
- **A-11** Environment variables in connection fields · paid
  - [ ] core
  - [ ] Linux
  - [ ] Windows
- **A-12** Not taken on Linux and Windows (D-08): masking rules across the grid, copies, exports, AI and MCP. Masking there is in share links only (#4253)
- **A-13** Generate test rows: up to 1M, foreign-key aware, seeded
  - [ ] core
  - [ ] Linux
  - [ ] Windows
- **A-14** Join builder from foreign keys
  - [ ] core
  - [ ] Linux
  - [ ] Windows
- **A-15** ER diagram editing (add keys and columns) and Mermaid, DOT and PDF export
  - [ ] core
  - [ ] Linux
  - [ ] Windows
- **A-16** Data dictionary export to Markdown and HTML
  - [ ] core
  - [ ] Linux
  - [ ] Windows
- **A-17** Copy tables and databases across connections and engines, with type translation
  - [ ] core
  - [ ] Linux
  - [ ] Windows
- **A-18** Routine debugger for PL/pgSQL
  - [ ] core
  - [ ] Linux
  - [ ] Windows
- **A-19** Live messages: PostgreSQL LISTEN/NOTIFY, Redis channels
  - [ ] core
  - [ ] Linux
  - [ ] Windows
- **A-20** Data Files: open CSV, JSON and Excel without importing, through the DuckDB driver
  - [ ] core
  - [ ] Linux
  - [ ] Windows

## Phase 5: Engines

The core has 9 drivers; macOS has 48 engine types. Linux and Windows link drivers at compile time ([core ADR 0025](core/docs/decisions/0025-linux-and-windows-link-their-drivers.md)), so each engine is a core crate on a client library that meets [adding-drivers.md, The client library](linux/docs/adding-drivers.md#1-the-client-library): maintained on crates.io, TLS through aws-lc-rs, a stream or Unix socket transport for SSH, and a way to stop a statement.

Microsoft's mssql-tds is checked again each release as a SQL Server client. Today its TLS on Linux goes through OpenSSL and it takes no outside pull requests, so tiberius stays.

### On the existing drivers

- **E-01** MariaDB as its own entry on Windows
  - [ ] Windows
- **E-02** Test and list Redshift, CockroachDB, YugabyteDB, TiDB, OceanBase, Databend and Valkey (untested today)
  - [ ] core
  - [ ] Linux
  - [ ] Windows
- **E-03** MongoDB sharded clusters and Amazon Keyspaces tested
  - [ ] core

### New drivers, by survey demand

- **E-04** Oracle · STD · blocked: the oracle crate has one maintainer, no release since 2025-01-02, and needs the proprietary Oracle client; checked again each release
  - [ ] core
  - [ ] Linux
  - [ ] Windows
- **E-05** Snowflake, over the SQL REST API · STD
  - [ ] core
  - [ ] Linux
  - [ ] Windows
- **E-06** BigQuery, over REST · STD
  - [ ] core
  - [ ] Linux
  - [ ] Windows
- **E-07** Trino and Presto, over HTTP · STD
  - [ ] core
  - [ ] Linux
  - [ ] Windows
- **E-08** libSQL/Turso and Cloudflare D1, over HTTP · ADV
  - [ ] core
  - [ ] Linux
  - [ ] Windows
- **E-09** DynamoDB · ADV
  - [ ] core
  - [ ] Linux
  - [ ] Windows
- **E-10** Elasticsearch and OpenSearch · ADV
  - [ ] core
  - [ ] Linux
  - [ ] Windows
- **E-11** Kafka, Neo4j, InfluxDB, etcd, Typesense and the rest of macOS's registry, on user demand
  - [ ] core
- **E-12** Dropped: engines added after install on Windows. Linux and Windows link drivers for good (D-03, [core ADR 0025](core/docs/decisions/0025-linux-and-windows-link-their-drivers.md))

## Phase 6: Quality bars

Linux already holds each bar; these bring Windows to it, plus one shared item.

- [x] **Q-01** Large-catalog case on Windows: 100 schemas of 500 tables and one database of 50,000; the sidebar, its search and completion within time bounds (PostgreSQL and MySQL live cases, per-schema catalog reads, object folders, search, completion and resident growth; #5103)
- [ ] **Q-02** 1,000,000-row paging and export on Windows, with bounds on time and resident memory
- [x] **Q-03** The value corpus on Windows: dates at their extremes, decimals, JSON, UUIDs, Unicode and binary read back correctly per engine: #5086
- [x] **Q-04** Kill-during-save recovery test on Windows: #5088
- [ ] **Q-05** Windows manual pass: Narrator, the keyboard alone, high contrast, 200% text
- [ ] **Q-06** Cold start and memory budgets in CI on Linux and Windows (survey reason 1); the first Windows launch took 16.7 s with JIT
- [x] **Q-07** On Windows, offer the crash report on the next launch, as Linux does: #5085
- [ ] **Q-08** Security review of the Windows surfaces in `.oss-scanner/threat_model.md` before the first release, as Linux had before beta.1

## Phase 7: Sync and teams

A TablePro sync service on every platform (D-01), run by us or on a customer's servers, as [core ADR 0044](core/docs/decisions/0044-sync-through-one-service-run-by-us-or-on-premises.md) designs it. macOS and iOS keep iCloud beside it, and each device picks one. One engine in the core runs both, with CloudKit as a Swift transport, and iCloud gains no new kind ([core ADR 0054](core/docs/decisions/0054-one-sync-engine-in-the-core-for-tablepro-sync-and-icloud.md)). It syncs connections and groups, secrets encrypted end to end, saved queries, query history and settings, and Team Library; Team Catalog stays a shared folder. iCloud Sync, Team Library and Team Catalog are 3 of the 10 paid features.

Phase 7 runs now as its own lane, ahead of [Order](#order) (D-06). The account slice of [core ADR 0010](core/docs/decisions/0010-macos-on-the-core.md) moved the Mac's account onto `tablepro-account` through TableProFFI in #4470. macOS comes first, then iOS. Linux comes after its 0.1.0, Windows after its first public release, and Android after its first release. Every part is built first, and how releases stage it is decided later.

- **T-01** Design ADR: the data model, conflict rules (field by field, as core ADR 0010 merges CloudKit records), end-to-end encryption of secrets and key recovery, whether query history syncs, and iCloud beside the service on macOS
  - [ ] core
- **T-02** The service: storage per account and team, the sync API, the entitlement check (core ADR 0016)
  - [ ] server
- **T-03** Sync engine in the core (`tablepro-sync`): pull, push, an offline queue on disk, approvals and moves between providers, for TablePro Sync and for iCloud through a CloudKit transport the Swift apps implement ([core ADR 0054](core/docs/decisions/0054-one-sync-engine-in-the-core-for-tablepro-sync-and-icloud.md)). Records are T-10 and keys T-11
  - [ ] core
- **T-04** Connections, groups, tags, colours and SSH profiles, without their secrets
  - [ ] Linux
  - [ ] Windows
  - [ ] iOS
  - [ ] Android
- **T-05** Secrets encrypted on the device before they leave it, never readable on the server; part of the first self-hosted release
  - [ ] core
  - [ ] Linux
  - [ ] Windows
  - [ ] iOS
  - [ ] Android
- **T-06** Saved queries with their keywords, query history, favourites and settings
  - [ ] Linux
  - [ ] Windows
  - [ ] iOS
  - [ ] Android
- **T-07** Team Library and Team Catalog: shared connections and queries with roles, as on macOS
  - [ ] core
  - [ ] server
  - [ ] Linux
  - [ ] Windows
  - [ ] iOS
  - [ ] Android
- **T-08** macOS and iOS on the service: everything T-04 to T-07 sync, beside iCloud, a setting to pick one, and a move from iCloud to the service and back. iCloud sync itself moves onto the core engine first, with the Swift sync metadata still written while the previous stable reads it
  - [ ] macOS
  - [ ] iOS
- **T-09** iOS account: sign-in through `tablepro-account` via TableProFFI, the `tablepro-ios` OAuth client and the `ios` device platform
  - [x] server
  - [x] iOS
- **T-10** Records in the core (`tablepro-records`): kinds, record ids, field classes, the field merge and the CloudKit mapping, one set for both providers
  - [ ] core
- **T-11** Keys in the core (`tablepro-keys`): the end-to-end crypto, with signed logs, envelopes and recovery
  - [ ] core
- **T-12** Android account: sign-in through `tablepro-account` via the Kotlin FFI bindings, the `tablepro-android` OAuth client and the `android` device platform
  - [ ] server
  - [ ] Android

## Phase 8: Beyond the market

Survey features no client covers on every platform, and the macOS app lacks them too, so each has a macOS box. All but G-06 and G-12 were taken (D-05).

- **G-01** SQL notebooks: SQL and Markdown cells with results (only VS Code mssql since Azure Data Studio retired) (#3618)
  - [ ] core
  - [ ] Linux
  - [ ] Windows
  - [ ] macOS
- **G-02** Scheduled jobs: export, backup or run SQL on a schedule, with a notification (Navicat, DBeaver PRO, TablePlus 27.2) (#3621)
  - [ ] core
  - [ ] Linux
  - [ ] Windows
  - [ ] macOS
- **G-03** Go to definition, find usages and rename in SQL (DataGrip, Navicat 18, dbForge) (#4276)
  - [ ] core
  - [ ] Linux
  - [ ] Windows
  - [ ] macOS
- **G-04** Object dependencies: uses and used by (DataGrip, DBeaver, SSMS, pgAdmin)
  - [ ] core
  - [ ] Linux
  - [ ] Windows
  - [ ] macOS
- **G-05** Schema in version control: compare a database against SQL files or migrations (SSMS, VS Code mssql, dbForge, DBeaver PRO)
  - [ ] core
  - [ ] Linux
  - [ ] Windows
  - [ ] macOS
- **G-06** Not taken (D-05): a visual MongoDB aggregation pipeline builder (Navicat)
- **G-07** Column profiling: nulls, distinct values, distribution (Navicat 17) (#4276)
  - [ ] core
  - [ ] Linux
  - [ ] Windows
  - [ ] macOS
- **G-08** Pivot tables on a result (dbForge, Navicat)
  - [ ] core
  - [ ] Linux
  - [ ] Windows
  - [ ] macOS
- **G-09** Edit tables with no primary key through `ctid` or `rowid`, with a warning (DBeaver, DataGrip)
  - [ ] core
  - [ ] Linux
  - [ ] Windows
  - [ ] macOS
- **G-10** Server log viewer and live trace such as Extended Events (SSMS, Querious, MySQL Workbench)
  - [ ] core
  - [ ] Linux
  - [ ] Windows
  - [ ] macOS
- **G-11** Run a query every N seconds and chart it (DbVisualizer)
  - [ ] core
  - [ ] Linux
  - [ ] Windows
  - [ ] macOS
- **G-12** Not taken (D-05): a browser-hosted edition (CloudBeaver, DbGate, pgAdmin server mode)

## Phase 9: Android app

A native Android app in Kotlin and Jetpack Compose on the shared Rust core through Kotlin FFI bindings, the way Linux and Windows build on the core (D-07). The bar is the iPhone and iPad app in a mobile shape: the same connections, browsing, editing, SQL, transfer and account, adapted to touch and to phones, tablets and foldables, with Material 3, dynamic colour and dark mode, and without the desktop admin and paid tiers. A fast-follow lane after Linux 0.1.0 and the first public Windows release. The first release opens PostgreSQL, MySQL and MariaDB, SQLite, MongoDB and Redis; DuckDB, SQL Server, ClickHouse and Cloudflare D1 follow, since each C driver is its own NDK build.

Core first, as everywhere: logic lands in a core crate and the FFI before the Android UI uses it, so Android shares the surface Phase 1 built and does not repeat the iOS app's Swift path. Sync and Team for Android are in [Phase 7](#phase-7-sync-and-teams) (T-04 to T-07 and T-12); Android has no iCloud. `iOS: yes` marks a feature the iPhone and iPad app already has, the mobile reference; `macOS: yes` marks one only the desktop apps have; `needs C-xx` names the core surface the item builds on.

### Core and build

- [ ] **AND-01** Kotlin bindings for the FFI: the uniffi Kotlin backend over `core/crates/ffi`, the JNI loader and the async and callback runtime, so Android calls the same surface as Linux and Windows · CORE
- [ ] **AND-02** The core's drivers built for Android: 64-bit NDK targets (arm64-v8a, with x86_64 for the emulator), 16 KB page alignment (required from Android 15), TLS through aws-lc-rs, the in-process libssh2 transport, and SQLite bundled, the other C drivers added as their engines land, linked at compile time ([core ADR 0025](core/docs/decisions/0025-linux-and-windows-link-their-drivers.md)) · CORE
- [ ] **AND-03** Secret store on the Android Keystore, device-only by default, with a biometric app lock and auto-lock, as the iPhone and iPad app gates with Face ID · CORE · iOS: yes
- [ ] **AND-04** Background transfer and lifecycle: a foreground service and WorkManager so an export or import keeps running off screen, with scene state restored · STD · iOS: yes

### First public release

- [ ] **AND-05** Maintainer setup: the Play Console app, Play App Signing and an upload key, the package name, the `android-release` secrets, and the publishing service account · CORE
- [ ] **AND-06** Distribution: Google Play as an AAB and a sideload APK from the site, an in-app update check through the Play in-app-update API, with stable and beta tracks · STD
- [ ] **AND-07** An Android 9 (API 28) floor, 64-bit only, and the phone, tablet, foldable and ChromeOS form factors in both orientations · CORE
- [ ] **AND-08** CI: build the AAB and APK and run unit and instrumented tests on an emulator matrix · CORE

### Connections

- [ ] **AND-09** Connection library: groups and subgroups, tags, favourites, colour and icon, manual sort, drag into groups, Recent and Projects · CORE · iOS: yes · needs C-22
- [ ] **AND-10** Connection form: host, port, user, password and database; SQLite and DuckDB file picker and Create New; Cloudflare D1; MongoDB hosts, auth and SRV; Oracle service and role; Test Connection · CORE · iOS: yes
- [ ] **AND-11** Password kept in the Keystore or asked every time, a Safe Mode level and an Environment label per connection (the production cue) · CORE · iOS: yes
- [ ] **AND-12** TLS: the SSL mode per engine, CA and client certificate and key by file or paste, and PKCS#12 import · CORE · iOS: yes
- [ ] **AND-13** SSH: a tunnel with password, private-key or keyboard-interactive auth, TOTP 2FA, jump hosts, host-key verification, and following an SSH profile defined on the Mac · CORE · iOS: yes
- [ ] **AND-14** Cloud IAM sign-in: AWS RDS and Aurora, Google Cloud SQL, Microsoft Entra ID and AWS SSO · STD · iOS: yes
- [ ] **AND-15** Import and export the connections file without secrets, and import TablePro's connection-share bundle · STD · iOS: yes · needs C-22
- [ ] **AND-16** Paste a database URL on the list to start a connection (the iPhone and iPad app lacks it) · STD · macOS: yes

### Sidebar

- [ ] **AND-17** Object list: tables and views with a row-count badge, search and pull to refresh, with the database and schema switchers per connection · CORE · iOS: yes
- [ ] **AND-18** Object actions through Safe Mode: Copy Name, Show CREATE, Truncate, Drop and Export · CORE · iOS: yes · needs C-05
- [ ] **AND-19** Routine, trigger and sequence nodes, their definition read-only (the iPhone and iPad app lacks them) · STD · macOS: yes · needs C-05
- [ ] **AND-20** Columns, indexes and keys under a table node (the iPhone and iPad app lacks them) · STD · macOS: yes · needs C-05

### Grid

- [ ] **AND-21** Browsing in a card list or a grid with the key column frozen, paging with a page size and Go to Page, and a row count · CORE · iOS: yes
- [ ] **AND-22** Filters: per-column operators, match any or all, kept per table, plus a raw WHERE and filter by a cell's value (the iPhone and iPad app has only structured filters) · CORE · iOS: yes · needs C-01
- [ ] **AND-23** Value viewers for long text, JSON as a tree and as text, binary as hex and images, with lazy load of a truncated cell · CORE · iOS: yes
- [ ] **AND-24** Follow a foreign key to the referenced row, and show referencing rows · CORE · iOS: yes
- [ ] **AND-25** Selection: a summary of count, sum, average, min and max, and Copy, Export or Delete the selection (the iPhone and iPad app has only a count) · STD · iOS: yes · needs C-11
- [ ] **AND-26** Copy as CSV, TSV, JSON, Markdown, SQL INSERT or an IN clause, to the clipboard or the share sheet · CORE · iOS: yes · needs C-11
- [ ] **AND-27** Column reorder, hide and freeze kept per table, and multi-column sort (the iPhone and iPad app pins only the first column) · STD · macOS: yes
- [ ] **AND-28** Find in the grid · STD · needs C-12
- [ ] **AND-29** Grid display settings: NULL text, date format, font and row height · STD · needs C-11

### Editing

- [ ] **AND-30** Edit a browsed row and insert a row: per-column value with a DEFAULT, NULL, empty and value state, a JSON editor, and read-only keyed and generated columns, under Safe Mode · CORE · iOS: yes · needs C-10
- [ ] **AND-31** Type editors: a date and time picker, an enum menu and a boolean toggle (the iPhone and iPad app has text and JSON only) · STD · macOS: yes
- [ ] **AND-32** Undo and redo of pending edits (the iPhone and iPad app has none) · STD · needs C-10
- [ ] **AND-33** Edit query results that read one keyed table (the iPhone and iPad app's results are read-only) · STD · needs C-21
- [ ] **AND-34** Paste rows from the clipboard · STD · needs C-03, C-10

### SQL editor

- [ ] **AND-35** A touch editor: syntax highlighting, an input-accessory bar with completion and quick keywords, run statement, selection or all with Stop, and the current-statement band · CORE · iOS: yes · needs C-08
- [ ] **AND-36** Completion: tables, columns, aliases, schemas, functions and keywords · CORE · iOS: yes · needs C-08
- [ ] **AND-37** Query history with search and rerun, and saved queries in folders · CORE · iOS: yes · needs C-06
- [ ] **AND-38** Formatter (the iPhone and iPad app lacks it) · STD · needs C-07
- [ ] **AND-39** Find and replace (the iPhone and iPad app lacks it) · STD
- [ ] **AND-40** Run a whole script with an error policy, one entry per result (the iPhone and iPad app runs all as one) · STD · needs C-09
- [ ] **AND-41** Snippets with tab stops (the iPhone and iPad app has only a SELECT template) · STD · needs C-15
- [ ] **AND-42** Open and save .sql files, with recent files (the iPhone and iPad app only imports them) · STD · needs C-04

### Structure

- [ ] **AND-43** Structure view: columns, indexes, foreign keys, comments and the CREATE statement (the iPhone and iPad app shows columns, indexes and keys only) · CORE · iOS: yes · needs C-05
- [ ] **AND-44** Table designer: create and alter columns, indexes and foreign keys with the SQL reviewed (the iPhone and iPad app is read-only) · STD · macOS: yes · needs C-05

### Import and export

- [ ] **AND-45** Export a table, a view or a result to CSV, JSON, XLSX, SQL INSERT, Markdown and MQL, with progress and Stop, in the background · CORE · iOS: yes · needs C-02
- [ ] **AND-46** Import CSV, JSON and XLSX into a table with a column mapping · CORE · iOS: yes · needs C-03
- [ ] **AND-47** Import a SQL file and export a database dump · CORE · iOS: yes · needs C-04
- [ ] **AND-48** HTML, XML and JSON Lines export (the iPhone and iPad app lacks them) · STD · needs C-02

### NoSQL

- [ ] **AND-49** Redis key tabs: the value by type, length, TTL and paging, and raw commands · CORE · iOS: yes
- [ ] **AND-50** MongoDB: documents as JSON with a tree view, a document count, raw filters and MQL export · STD · iOS: yes
- [ ] **AND-51** Cassandra and ScyllaDB paging, which the iPhone and iPad app does not open · STD · macOS: yes

### Workspace

- [ ] **AND-52** A connection in Tables, Query, History and Info tabs, with a per-connection scene and multiple windows on tablets and foldables · CORE · iOS: yes
- [ ] **AND-53** Adaptive layout for phones, tablets and foldables, a pointer and external-keyboard shortcuts, and both orientations · CORE · iOS: yes
- [ ] **AND-54** Settings: account, security, sync, new-connection defaults, privacy and about, with grid and editor display settings · CORE · iOS: yes
- [ ] **AND-55** Every string localizable: English, Korean, Vietnamese and Simplified and Traditional Chinese, as the iPhone and iPad app ships · STD · iOS: yes
- [ ] **AND-56** Accessibility: TalkBack labels and hints, large display size and reduce motion · CORE · iOS: yes
- [ ] **AND-57** A home-screen widget for quick connect and a live notification for a running query, as the iPhone and iPad app has a widget and a Live Activity · STD · iOS: yes
- [ ] **AND-58** App Actions and Assistant shortcuts to open a connection and add rows, and app links, as the iPhone and iPad app has App Intents · STD · iOS: yes
- [ ] **AND-59** Open Quickly: objects, saved and past queries (the iPhone and iPad app lacks it) · STD · needs C-13
- [ ] **AND-60** A toast when a long query finishes in a background tab (the iPhone and iPad app lacks it) · STD

### AI, account, integration

- [ ] **AND-61** AI assistant: providers, chat with schema context, Explain, Review, Optimize and Fix, and an AI policy per connection (the iPhone and iPad app has no AI) · STD · macOS: yes · needs C-17
- [ ] **AND-62** Account page: sign in to a TablePro account or a company server, the device list, and the paid-feature gate on the macOS license (D-02) · STD · iOS: yes · needs C-19
- [ ] **AND-63** `tablepro://` and database URL links, file associations for .sql, SQLite and DuckDB files, and share-sheet export · STD · iOS: yes

### Quality bars

- [ ] **AND-64** Real-hardware pass: a phone, a tablet or foldable, the oldest supported Android, and a signed Play build
- [ ] **AND-65** Accessibility pass: TalkBack, the keyboard alone, large text and high contrast
- [ ] **AND-66** Cold start and memory budgets in CI (survey reason 1)
- [ ] **AND-67** The value corpus on Android: dates at their extremes, decimals, JSON, UUIDs, Unicode and binary read back per engine
- [ ] **AND-68** Kill-during-save recovery test
- [ ] **AND-69** A dated week of daily use
- [ ] **AND-70** Security review of the Android surfaces in `.oss-scanner/threat_model.md` before the first release

## Decisions

Answered by the maintainer on 2026-11-13, D-08 on 2026-11-14, D-06 amended on 2026-11-24, and D-07 amended on 2026-12-03.

| ID | Question | Decision |
|---|---|---|
| D-01 | Sync and team features on Linux and Windows | A TablePro sync service on every platform, with iCloud kept beside it on macOS ([Phase 7](#phase-7-sync-and-teams)). It reverses the Linux roadmap's earlier "no cloud sync through a TablePro service" |
| D-02 | Paid features on Linux and Windows | One license and one feature gate on all three platforms |
| D-03 | Engines added after install on Windows | No. Linux and Windows link drivers at compile time for good ([core ADR 0025](core/docs/decisions/0025-linux-and-windows-link-their-drivers.md)) |
| D-04 | The bar for the first public Windows release | Phase 0 plus every CORE item in Phase 2, with no public build before |
| D-05 | Which survey gaps to take | All but G-06 and G-12 ([Phase 8](#phase-8-beyond-the-market)) |
| D-06 | Which comes first | Linux 0.1.0, then Phase 1 and Windows ([Order](#order)). Amended 2026-11-24: Phase 7 runs now as its own lane, ahead of this order ([Phase 7](#phase-7-sync-and-teams)) |
| D-07 | An Android app | Yes. Native Kotlin and Jetpack Compose on the shared Rust core, at the iPhone and iPad app's bar in a mobile shape, as a fast-follow lane after Linux 0.1.0 and the first public Windows release ([Phase 9](#phase-9-android-app)). Amended 2026-12-03, reversing the earlier "Not now" |
| D-08 | Masking on Linux and Windows | In share links only: no rules per connection, and no masking in the grid, exports, MCP or the assistant ([core ADR 0028](core/docs/decisions/0028-data-masking.md)) |

## Out of scope

- Drivers added after install on Linux and Windows ([core ADR 0025](core/docs/decisions/0025-linux-and-windows-link-their-drivers.md))
- Embedded scripting: JavaScript, Python, Lua. SQL is enough, and a scripting engine widens the attack surface
- AppImage and Snap ([Linux ADR 0018](linux/docs/decisions/0018-ppa-copr-and-flathub-later.md), [0041](linux/docs/decisions/0041-beta-repositories-and-release-packages.md))
- KDE-native styling: the Linux app runs with the Adwaita style everywhere
- G-06 and G-12 (D-05)
- A-12 on Linux and Windows (D-08)

## Sources

- Code inventories of `apple/`, `linux/`, `windows/` and `core/` at `8581bd6c7`, and the docs site clone (last commit 2026-10-28, behind the app: Neo4j, InfluxDB, Qdrant, Memcached, StarRocks, masking, Table Health, Live Messages, result tabs and account sign-in have no page yet).
- Survey, from official feature pages and 2025-2026 release notes:
  - DataGrip: https://www.jetbrains.com/help/datagrip/2026.3/release-notes-datagrip.html
  - DBeaver: https://dbeaver.com/edition/, https://dbeaver.io/news/
  - TablePlus: https://tableplus.com/osx/changelog
  - Navicat: https://www.navicat.com/en/navicat-18-highlights
  - Beekeeper Studio: https://www.beekeeperstudio.io/features
  - DbVisualizer: https://www.dbvis.com/whatsnew
  - pgAdmin: https://www.pgadmin.org/news/
  - SSMS 22: https://learn.microsoft.com/ssms/release-notes-22
  - VS Code mssql: https://learn.microsoft.com/en-us/sql/tools/visual-studio-code-extensions/mssql/mssql-extension-visual-studio-code
  - DbGate: https://www.dbgate.io/features
  - Postico 2: https://releases.eggerapps.at/postico2/changelog
  - Sequel Ace: https://github.com/Sequel-Ace/Sequel-Ace/releases
  - Also HeidiSQL, dbForge (search summaries only, devart.com refuses fetches), MySQL Workbench, Antares, Querious, Chat2DB.
- Reasons users switch: about 20 Hacker News threads and GitHub trackers, for example https://news.ycombinator.com/item?id=39660592, https://news.ycombinator.com/item?id=46078571, https://github.com/TablePlus/TablePlus/issues/2669.
