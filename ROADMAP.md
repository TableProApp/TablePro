# Roadmap

The work left on the Linux, Windows, iOS and Android apps, the core under them and the sync service. The bar is the macOS app plus what the market expects from a daily-use client. What the Linux app does today is in [linux/docs/features.md](linux/docs/features.md).

Only open work is listed here, checked against the code on 2026-12-23. A finished item leaves the list; the pull request and the ADR are its record.

## How to track

- Each item names what is left. Unless its line says otherwise, a Phase 3 to 5 item is open in the core, on Linux and on Windows, and a Phase 8 item on macOS too.
- When a pull request finishes part of an item, cut that part from the line. When it finishes the item, delete the line, or move the ID to [Finished, still cited](#finished-still-cited) if a file names it: `git grep -n '<ID>'`.
- IDs never change and are never reused. A new item takes the next free number of its letter: R-17, C-24, W-63, S-46, A-21, E-13, Q-09, T-13, G-13, AND-90, D-09.
- Tier: **CORE** every daily user expects it, **STD** most serious clients have it, **ADV** a pro-tier differentiator.
- The macOS app has every Phase 3 and 4 item and is its reference, unless the line says otherwise. `paid` means it is a paid feature there.
- `server` is work in tablepro-cloud, outside this repository.

## Order

1. The Windows items of Phase 0, which finish the release outside the Microsoft Store. Every CORE item of Phase 2 is done.
2. Phases 3 to 8, by tier and demand.
3. Android (Phase 9): its own lane, open now that Windows is on the Microsoft Store (D-07). A Windows defect goes first.

Phase 7 runs as its own lane, ahead of this order (D-06). Linux 0.1.0 shipped on 2026-12-15, and Windows 0.1.0 reached the Microsoft Store on 2026-12-23.

## Principles

- Core first: logic that two apps need lands in a core crate and the FFI before an app's UI uses it. A Linux move keeps Linux's behavior and switches Linux to the core version in the same PR.
- Native UI per platform (`AGENTS.md`), no shared UI layer.
- Linux and Windows link their drivers at compile time for good ([core ADR 0025](core/docs/decisions/0025-linux-and-windows-link-their-drivers.md)); iOS and Android link theirs in too.
- One license and one feature gate on every platform (D-02).
- A new question that would reverse a decision goes under [Decisions](#decisions) as the next D item, and waits for the maintainer.

## Phase 0: Release blockers

### Windows outside the Microsoft Store

- **R-02** Maintainer setup, `windows/RELEASING.md` steps 1-6: tag rulesets, Artifact Signing with a Public Trust profile, the OIDC app registration, the `windows-release` secrets, `WINDOWS_SIGNING_*` and `WINDOWS_PUBLISHER` (permanent after the first release), the `windows-winget` environment
- **R-04** Real hardware: Windows 10 build 17763, Native AOT, Mica on a GPU, TabView in the title bar on Windows 10, loading from a signed MSIX (ADR 0001, 0004)
- **R-09** The first `windows-v*` tag, once the rest of this list is done: the signed package on GitHub, its update channel and winget

### After Linux 0.1.0

- **R-14** #4099 (KDE Wallet prompt opens behind the window) and #4101 (`flatpak list` shows "Usage data") are fixed upstream in [xdg-desktop-portal#2203](https://github.com/flatpak/xdg-desktop-portal/pull/2203) and [flatpak#6965](https://github.com/flatpak/flatpak/pull/6965). Once an xdg-desktop-portal release has #2203, pass `parent_window` and `activation_token` to RetrieveSecret; ksecretd's side is [KDE bug 528518](https://bugs.kde.org/show_bug.cgi?id=528518)
- **R-15** The Flathub manifest and exception request, by the maintainer, under [Flathub's requirements](linux/docs/decisions/0041-beta-repositories-and-release-packages.md#context) (#3640)
- **R-16** An AUR PKGBUILD, kept by the community (#3639)

## Phase 1: Core enablers

Linux paths are under `linux/crates/app/src/`.

- **C-02** Export through the FFI: TSV, and the move of the sinks and the ledger in `ui/export/` into the core
- **C-11** Hex dump: Windows shows the offset and character columns the core's `grid::hex_dump` now gives. The core and Linux are done
- **C-23** uniffi 0.32.2 with uniffi-bindgen-cs v0.12.1+v0.32.2 (core ADR 0002), then 0.33 once uniffi-bindgen-cs supports it. Android needs both: 0.31's Kotlin can crash at launch ([uniffi#2939](https://github.com/mozilla/uniffi-rs/issues/2939)), and 0.33 fixes a use-after-free ([uniffi#3103](https://github.com/mozilla/uniffi-rs/issues/3103))

## Phase 2: Windows daily use

- **W-60** `tablepro://` and database URL links · STD: `tablepro://import` still opens nothing until the core connection record carries every macOS field, `integrations/pair` waits on A-09, and matching a database URL to a saved connection waits on that logic moving into the core

## Phase 3: Standard features

### Connections

- **S-01** SOCKS5 and HTTP proxy with remote DNS · STD. Core: a `TransportKind` beside DirectTcp, SshForward and LocalSocket
- **S-02** Cloud IAM sign-in: AWS RDS and Aurora tokens, Google Cloud SQL IAM · STD. Core: an `AuthMode` beside Password and Kerberos
- **S-03** Microsoft Entra ID for SQL Server (core ADR 0005) · STD
- **S-04** Startup SQL per connection · STD
- **S-05** Password from a command, an environment variable or a file; 1Password, Vault and AWS Secrets Manager after · ADV
- **S-06** Reusable SSH profiles · STD
- **S-07** Encrypted connection export with secrets · STD · paid
- **S-08** Kerberos for PostgreSQL and MySQL; an SPN override for SQL Server outside the client's realm (a tiberius change) · ADV
- **S-09** Pre-connect and post-disconnect scripts; a tunnel command (kubectl port-forward, AWS SSM) · ADV

### Grid and editing

- **S-10** Saved filter presets and a default filter per table · STD
- **S-11** Foreign key value picker in the cell editor · STD · Linux, Windows
- **S-12** Edit binary values from and to a file; array and spatial values · STD
- **S-13** A clock in the grid's cell editor (Row Details has one) · STD · Linux
- **S-14** Display As: UUID forms, Unix timestamps, JSON inside text; MessagePack, Protobuf and PHP after · ADV
- **S-15** Search a value across every table · ADV

### SQL editor

- **S-16** Query parameters (`:name`, `?`) with a prompt, LIKE and IN expansion · STD. Core: a parameter scan in `sql_syntax`, binding per driver
- **S-17** Linux (#3655): the EXPLAIN tree on engines other than PostgreSQL, the diagram, and EXPLAIN ANALYZE where the engine has it · STD; Windows: the compare modes. The core's plan model is done
- **S-18** Result tabs: keep earlier results, pin one, compare two · STD · Linux, Windows
- **S-19** Split editor or tab groups · STD · Linux, Windows; not on macOS (#4276)
- **S-20** Inline diagnostics: syntax errors, unknown tables and columns · ADV; partly on macOS
- **S-21** Shortcut customization with conflicts and reset · STD · Linux
- **S-22** Commands in Open Quickly (Linux finds objects and queries only) · STD · Linux; partly on macOS

### Structure and objects

- **S-23** Create and edit views, routines and triggers; refresh materialized views · STD
- **S-24** Check constraints and partitions in the structure tab · STD; partly on macOS
- **S-25** Drag to reorder columns, with the ALTER previewed · STD · Linux, Windows
- **S-26** Users, roles and privileges for MySQL, MariaDB, PostgreSQL and SQL Server · STD
- **S-27** PostgreSQL enum, composite and domain types; extensions · STD
- **S-28** Rename and drop views, routines and triggers from the sidebar; Copy Name · CORE · Linux

### Admin

- **S-30** Server variables and status · STD · Linux; partly on macOS
- **S-31** Maintenance: VACUUM, ANALYZE, REINDEX, OPTIMIZE, CHECK, REPAIR, SQLite integrity check · STD · Linux

### Import, export, transfer

- **S-32** Import JSON, JSON Lines and XLSX; CSV into a new table; lift Linux's 64 MiB CSV limit · STD
- **S-33** Export Parquet, and JSON Lines on Linux · STD
- **S-34** Copy rows to another connection with a column mapping · STD
- **S-35** Backup and restore through the engines' tools (pg_dump and pg_restore, mysqldump, mongodump). Flatpak needs `flatpak-spawn --host` or bundled tools; MSIX needs them on PATH. Windows still needs Back Up Database for a SQLite file, which the core already writes · STD (#3654)
- **S-36** Reusable export presets · STD; not on macOS

### NoSQL

- **S-37** Redis: edit values and TTL, create, rename and delete keys, a namespace tree · STD. Core: `write_batch` returns `Unsupported(Tables)` today
- **S-38** Redis Cluster and Sentinel; Valkey tested · ADV
- **S-39** MongoDB: index management, a document tree editor, validation rules · STD; partly on macOS

### Visualization

- **S-40** Charts from a result: bar, line, area, scatter · STD · paid · Linux, Windows
- **S-41** Map view for geometry columns · ADV

### Workspace

- **S-42** An app theme override and custom themes (Linux follows the system; Windows has Light, Dark, System) · STD · Linux, Windows
- **S-43** French, Korean, Turkish, Simplified and Traditional Chinese, which macOS ships · STD · Linux, Windows
- **S-44** GNOME Shell search provider for connections · STD · Linux
- **S-45** Every database on the server in the sidebar for PostgreSQL and SQL Server: the connection's own expanded and marked active, others opened when activated, system and template databases hidden behind a filter · STD · Windows (#4261)

## Phase 4: Advanced tier

- **A-01** Compare & Sync: the core compares and plans tables (`schema_diff`). Left are row diff, the other object kinds and CHECK constraints, running or saving the sync in the apps, and saved comparisons · paid (#3656)
- **A-02** Server Dashboard: metrics, slow queries, locks and blocking chains, replication status, saved-query tiles (#3657)
- **A-03** Table Health: bloat, unused and redundant indexes, missing keys, XID age, stale statistics, a fix script
- **A-04** Query Insights: most run, slowest, got slower, failures · paid
- **A-05** Data Rewind: restore values from before a save, kept 7 days · paid
- **A-06** AI agent mode: Linux whole; core and Windows: `@` context, slash commands and AI rules per connection
- **A-07** More AI providers: Gemini, xAI, OpenRouter, Copilot, Bedrock, llama.cpp
- **A-08** MCP client: the assistant calls outside MCP servers
- **A-09** MCP server parity: 47 tools, resources, prompts, subscriptions, scoped tokens, pairing, an activity log; client setup on Windows (Linux has it)
- **A-10** Linked SQL folders with Git status, commit, pull and push · paid
- **A-11** Environment variables in connection fields · paid
- **A-13** Generate test rows: up to 1M, foreign-key aware, seeded
- **A-14** Join builder from foreign keys
- **A-15** ER diagram editing (add keys and columns) and Mermaid, DOT and PDF export
- **A-16** Data dictionary export to Markdown and HTML
- **A-17** Copy tables and databases across connections and engines, with type translation
- **A-18** Routine debugger for PL/pgSQL
- **A-19** Live messages: PostgreSQL LISTEN/NOTIFY, Redis channels
- **A-20** Data Files: open CSV, JSON and Excel without importing, through the DuckDB driver

## Phase 5: Engines

Each engine is a core crate on a client library that meets [adding-drivers.md, The client library](core/docs/adding-drivers.md#1-the-client-library).

Microsoft's mssql-tds is checked again each release as a SQL Server client. Today its TLS on Linux goes through OpenSSL and it takes no outside pull requests, so tiberius stays.

- **E-01** MariaDB as its own entry · Windows
- **E-02** Test and list Redshift, YugabyteDB, TiDB, OceanBase, Databend and Valkey
- **E-03** MongoDB sharded clusters and Amazon Keyspaces tested · core
- **E-05** Snowflake, over the SQL REST API · STD
- **E-06** BigQuery, over REST · STD
- **E-07** Trino and Presto, over HTTP · STD
- **E-08** Cloudflare D1, over HTTP, and sharing libSQL connections with the Mac app through sync and import · ADV
- **E-09** DynamoDB · ADV
- **E-10** Elasticsearch and OpenSearch · ADV
- **E-11** Kafka, Neo4j, InfluxDB, etcd, Typesense and the rest of macOS's registry, on user demand

## Phase 6: Quality bars

- **Q-01** Large-catalog case on Windows: the sidebar's rows in a UI test. The catalog reads and models are bounded (#5103)
- **Q-05** Windows manual pass: Narrator, the keyboard alone, high contrast, 200% text
- **Q-06** Cold start and memory budgets in CI on Linux and Windows
- **Q-08** Security review of the Windows surfaces in `.oss-scanner/threat_model.md` before the first release, as Linux had before beta.1

## Phase 7: Sync and teams

A TablePro sync service on every platform (D-01), run by us or on a customer's servers ([core ADR 0044](core/docs/decisions/0044-sync-through-one-service-run-by-us-or-on-premises.md)), beside iCloud on macOS and iOS. One engine in the core runs both, and iCloud gains no new kind ([core ADR 0054](core/docs/decisions/0054-one-sync-engine-in-the-core-for-tablepro-sync-and-icloud.md)). The core engine and the Mac have T-04 to T-07 in code, and Windows all but Team Catalog. iOS is next, then Linux, and Android with its first public release. How releases stage it is decided later.

- **T-02** The service: storage per account and team, the sync API, the entitlement check (core ADR 0016) · server
- **T-04** Connections, groups, tags, colours and SSH profiles, without their secrets · Linux, iOS, Android
- **T-05** Secrets encrypted on the device before they leave it, never readable on the server · Linux, iOS, Android
- **T-06** Saved queries with their keywords, query history, favourites and settings · Linux, iOS, Android
- **T-07** Team Library and Team Catalog: shared connections and queries with roles · server, Linux, iOS, Android; Windows has Team Library, and Team Catalog is left
- **T-08** iOS on the service: everything T-04 to T-07 sync, beside iCloud, a setting to pick one, and a move both ways. iCloud sync itself moves onto the core engine first, with the Swift sync metadata still written while the previous stable reads it
- **T-12** Android account: sign-in through `tablepro-account` via the Kotlin FFI bindings, the `tablepro-android` OAuth client and the `android` device platform · server, Android

## Phase 8: Beyond the market

- **G-01** SQL notebooks: SQL and Markdown cells with results (#3618)
- **G-02** Scheduled jobs: export, backup or run SQL on a schedule, with a notification (#3621)
- **G-03** Go to definition, find usages and rename in SQL (#4276)
- **G-04** Object dependencies: uses and used by
- **G-05** Schema in version control: compare a database against SQL files or migrations
- **G-07** Column profiling: nulls, distinct values, distribution (#4276)
- **G-08** Pivot tables on a result
- **G-09** Edit tables with no primary key through `ctid` or `rowid`, with a warning
- **G-10** Server log viewer and live trace such as Extended Events
- **G-11** Run a query every N seconds and chart it

## Phase 9: Android app

Native Kotlin and Jetpack Compose on the core through Kotlin FFI bindings, at the iPhone and iPad app's bar in a mobile shape: touch, phones, tablets, foldables and Android laptops, Material 3, dynamic colour and dark mode, without the desktop admin tools (D-07). The first public release has every item below and sync, T-04 to T-07 and T-12. It opens PostgreSQL, MySQL and MariaDB, SQLite, MongoDB and Redis. SQL Server, ClickHouse and DuckDB follow, each behind its own Cargo feature. Cloudflare D1 needs a core driver first. Nothing is built yet. `*` marks what the iPhone and iPad app lacks; the rest has it as the reference.

- **Core and build**: **AND-01** Kotlin bindings for the FFI through uniffi's Kotlin backend, which loads through JNA, with result windows read over the C ABI in `window_abi.rs` (needs C-23) · **AND-02** the core for arm64-v8a and x86_64, with SSH through russh, SQLCipher, 16 KB page alignment and an Android check in the core's CI · **AND-85** one Cargo feature per engine in the FFI · **AND-74** what the core gets from its surroundings elsewhere and has to be given on Android: the phone's certificate authorities, DNS for `mongodb+srv`, a `known_hosts` file and a temporary folder. Without `known_hosts` a changed SSH host key goes unnoticed · **AND-71** a session checked when the app returns or the network changes, and redialed only if it is gone, since Android 14 closes the sockets of an app in the background · **AND-03** secrets under a key in the Android Keystore, left out of backups, with an app lock by biometrics or the screen lock · **AND-73** every kind of secret, SSH keys and certificates as bytes, and a key per jump host · **AND-04** one `dataSync` foreground service for a query, save, import or export that outlives the screen, with its notification and Stop · **AND-84** open tabs, SQL drafts and an unsaved row edit kept when the system ends the app, with the core's draft store through the FFI
- **Before their screens**: **AND-86** the data grid, which Android has no control for, proven against written frame times, with a decision record · **AND-87** the SQL editor on the platform's text field, proven the same way and with Vietnamese, Chinese and Korean keyboards
- **First public release**: **AND-05** maintainer setup: the Play Console account, the closed test Play asks of a new one, developer verification, the package name `app.tablepro`, our own signing key with an upload key, the `android-release` secrets, the publishing service account · **AND-06** Google Play as an AAB and a sideload APK under one signing key, stable and beta tracks; only the APK checks for updates, since Play forbids it · **AND-07** an Android 9 (API 28) floor, 64-bit only, on phones, tablets, foldables, ChromeOS and Android laptops in both orientations · **AND-08** CI: the AAB and APK, unit tests on the host build of the core, a minified release build, and instrumented tests on an emulator matrix · **AND-88** what Play asks for: no price or purchase link in the app, a way to delete the account, the Data safety form and the foreground service declaration · **AND-79** first run: a sample database, What's New, and usage data off until the person agrees · **AND-89** crash reports the person chooses to send
- **Connections**: **AND-09** library: groups, tags, favourites, colour and icon, sort, Recent, Projects · **AND-10** form per engine with Test Connection, MySQL without a database name included · **AND-81** the local network permission of Android 17, asked for when a connection needs it, with an error of its own from the core, since a refusal looks like a timeout · **AND-11** password kept, or asked every time `*`, Safe Mode level and Environment label · **AND-72** all six Safe Mode levels enforced in the core, with a proof for those that ask for one: it runs three and turns the rest into Read-Only · **AND-12** TLS modes, certificates by file or paste, PKCS#12 import in the core · **AND-13** SSH: password, private key, keyboard-interactive, TOTP, jump hosts, host key verification, SSH profiles from the Mac · **AND-14** cloud IAM: AWS RDS and Aurora, Google Cloud SQL, Entra ID, AWS SSO · **AND-15** import and export connections without secrets, import a share bundle · **AND-76** the Mac's `.tablepro` file read and written by the core, plain and encrypted, with each connection's Environment · **AND-82** a connection this app cannot open stays in the list and says why · **AND-16** paste a database URL on the list `*`
- **Sidebar**: **AND-17** tables and views with a row count badge, search, pull to refresh, database and schema switchers · **AND-18** Copy Name, Truncate, Drop and Export, through Safe Mode; Show CREATE `*` · **AND-19** routine, trigger and sequence nodes, read-only `*` · **AND-20** columns, indexes and keys under a table `*`
- **Grid**: **AND-21** card list or grid with the key column frozen, page size, Go to Page, row count (needs AND-86) · **AND-75** a byte limit per page, and cut values with a type of their own, so a cut value is never copied or saved as the whole · **AND-22** filters per column, any or all, raw WHERE; kept per table, and filter by a cell's value `*` · **AND-23** viewers for long text and JSON, a truncated cell loaded on demand; hex and images `*` · **AND-24** follow a foreign key, and back `*` · **AND-25** selection: Copy, Export, Delete; sum, average, min and max `*` · **AND-26** copy as CSV, JSON or SQL INSERT; TSV, Markdown and an IN clause `*` · **AND-27** column reorder, hide and freeze, multi-column sort `*` · **AND-28** find in the grid `*` · **AND-29** NULL text, date format, font and row height `*`
- **Editing**: **AND-30** edit and insert rows with DEFAULT, NULL, empty and value states, a JSON editor, read-only key and generated columns, under Safe Mode · **AND-77** a bar while a transaction is open, and a question before a switch or disconnect ends it · **AND-31** date, enum and boolean editors `*` · **AND-32** undo and redo `*` · **AND-33** edit results that read one keyed table `*` · **AND-34** paste rows `*`
- **SQL editor**: **AND-35** touch editor: highlighting, an accessory bar, run statement, selection or all with Stop, current-statement band (needs AND-87) · **AND-36** completion · **AND-37** history with search and rerun, saved queries in folders · **AND-38** formatter `*` · **AND-39** find and replace `*` · **AND-40** a whole script with an error policy and one entry per result `*` · **AND-41** snippets with tab stops `*` · **AND-42** open and save .sql files, recent files `*`
- **Structure**: **AND-43** columns, indexes, foreign keys; comments and the CREATE statement `*` · **AND-44** table designer with the SQL reviewed `*`
- **Import and export**: **AND-83** files through the system's picker. A SQLite file is copied into the app, which says so and offers Save a Copy and Save Back, since SQLite needs its journal beside the file · **AND-45** a table, view or result to CSV, JSON, XLSX, SQL INSERT, Markdown and MQL, with progress and Stop (needs C-02) · **AND-46** import CSV, JSON and XLSX with a column mapping (needs S-32) · **AND-47** import a SQL file, export a database dump · **AND-48** HTML, XML and JSON Lines export `*`
- **NoSQL**: **AND-49** Redis key tabs: value by type, length, TTL, paging, raw commands · **AND-50** MongoDB documents as rows with JSON per cell, count, raw filters, MQL export; whole documents and a tree `*` · **AND-51** Cassandra and ScyllaDB paging, with their engines `*`
- **Workspace**: **AND-52** Objects, Queries and History, with rows and the editor in the detail pane and connection info in the menu; several windows · **AND-53** adaptive layout, pointer and keyboard shortcuts, both orientations, at Tier 2 of Google's [adaptive app quality](https://developer.android.com/docs/quality-guidelines/adaptive-app-quality) · **AND-54** settings · **AND-78** contents hidden in Recents, and a lock that covers dialogs · **AND-80** settings managed by an organization · **AND-55** English, Korean, Vietnamese, Simplified and Traditional Chinese · **AND-56** TalkBack, large display size, reduce motion · **AND-57** a home-screen widget · **AND-58** launcher shortcuts and app links · **AND-59** Open Quickly `*` · **AND-60** a message when a long query finishes elsewhere in the app, and a notification outside it `*`
- **AI, account, integration**: **AND-61** AI assistant with an AI policy per connection `*` · **AND-62** account page: sign-in to TablePro or a company server, the device list, the feature gate on the macOS license (D-02) · **AND-63** `tablepro://` and database URL links, file associations for CSV, TSV, JSON, XLSX, .sql and .tablepro, share-sheet export; SQLite files `*`
- **Quality bars**: **AND-64** real hardware: a phone, a tablet or foldable, a laptop, the oldest supported Android, a signed Play build · **AND-65** accessibility pass · **AND-66** cold start and memory budgets in CI, within Android 17's memory limit per app · **AND-67** the value corpus read back per engine · **AND-68** kill-during-save recovery test · **AND-69** a dated week of daily use · **AND-70** security review of the Android surfaces in `.oss-scanner/threat_model.md` before the first release

## Decisions

Answered by the maintainer on 2026-11-13, D-08 on 2026-11-14, D-06 amended on 2026-11-24, and D-07 amended on 2026-12-03 and 2026-12-28.

| ID | Question | Decision |
|---|---|---|
| D-01 | Sync and team features on Linux and Windows | A TablePro sync service on every platform, with iCloud kept beside it on macOS ([Phase 7](#phase-7-sync-and-teams)). It reverses the Linux roadmap's earlier "no cloud sync through a TablePro service" |
| D-02 | Paid features on Linux and Windows | One license and one feature gate on all three platforms: what is paid on macOS is paid there |
| D-03 | Engines added after install on Windows | No. Linux and Windows link drivers at compile time for good ([core ADR 0025](core/docs/decisions/0025-linux-and-windows-link-their-drivers.md)) |
| D-04 | The bar for the first public Windows release | Phase 0 plus every CORE item in Phase 2, with no public build before. Met by the Microsoft Store on 2026-12-23; what is left of Phase 0 is the release outside it |
| D-05 | Which survey gaps to take | All but G-06 and G-12 ([Phase 8](#phase-8-beyond-the-market)) |
| D-06 | Which comes first | Linux 0.1.0, then Phase 1 and Windows ([Order](#order)). Amended 2026-11-24: Phase 7 runs now as its own lane, ahead of this order ([Phase 7](#phase-7-sync-and-teams)) |
| D-07 | An Android app | Yes. Native Kotlin and Jetpack Compose on the shared Rust core, at the iPhone and iPad app's bar in a mobile shape, as a fast-follow lane after Linux 0.1.0 and the first public Windows release ([Phase 9](#phase-9-android-app)). Amended 2026-12-03, reversing the earlier "Not now". Amended 2026-12-28: work starts now, the first public release has all of Phase 9 and sync, and the app sells no plan, as on iPhone |
| D-08 | Masking on Linux and Windows | In share links only: no rules per connection, and no masking in the grid, exports, MCP or the assistant ([core ADR 0028](core/docs/decisions/0028-data-masking.md)) |

## Out of scope

- Drivers added after install on Linux and Windows (D-03), which was E-12
- Embedded scripting: JavaScript, Python, Lua. SQL is enough, and a scripting engine widens the attack surface
- AppImage and Snap ([Linux ADR 0018](linux/docs/decisions/0018-ppa-copr-and-flathub-later.md), [0041](linux/docs/decisions/0041-beta-repositories-and-release-packages.md))
- KDE-native styling: the Linux app runs with the Adwaita style everywhere
- G-06, a visual MongoDB aggregation pipeline builder, and G-12, a browser-hosted edition (D-05)
- A-12, masking rules across the grid, copies, exports, AI and MCP, on Linux and Windows (D-08)

## Finished, still cited

ADRs and code comments name these. Each is done.

- **C-05** structure through the FFI, **C-08** completion context in the core, **C-10** pending row edits keyed by primary key in the core, **C-12** highlight rules and find in grid in the core, **C-13** Open Quickly in the core, **C-14** ER diagram model in the core, **C-18** MCP server through the FFI, **C-21** query-result editing through the FFI
- **W-05** connect timeout field, **W-08** production cue, **W-11** database switcher, **W-33** replace and regular expressions, **W-34** .sql files, **W-48** Redis key tab, **W-50** Cassandra paging, **W-51** Open Quickly, **W-52** settings pages
- **T-01** the sync design ADR (core ADR 0044), **T-03** the sync engine in the core (core ADR 0054)
