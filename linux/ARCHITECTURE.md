# Architecture

TablePro for Linux is a GTK 4 and libadwaita app on top of the shared Rust core. This page explains the app. [`../core/ARCHITECTURE.md`](../core/ARCHITECTURE.md) explains the core: its crates, the drivers and how a connection works.

## Crate layout

```
linux/
├── meson.build                    build entry point; owns install and the build-time config
├── about.toml                     cargo-about settings for the third-party license notices
├── data/                          desktop entry, D-Bus service, AppStream metainfo and screenshots, GSettings schema, man page, icons, GResource, licenses
├── build-aux/flatpak/             Devel Flatpak manifest, lint exceptions and krb5.conf
├── build-aux/debian/, rpm/        .deb and .rpm packaging
├── build-aux/packaging/, tests/   scripts that build, check and smoke-test the packages, and their tests
├── build-aux/about/               templates that turn Cargo.lock into data/licenses
├── po/                            translation catalogue
└── crates/
    ├── app/                       binary, the GTK application, its windows and views
    └── platform/                  GSettings, the Secret Service through oo7, GLib's XDG directories
```

The Cargo workspace is at the top of the repository.

- `app` is the only crate that names every driver.
- `platform` has what the core leaves to each system: GSettings, the Secret Service and the XDG folders.

Drivers are built into the app. `build_registry` in `crates/app/src/lib.rs` registers each one before GTK starts. There are no plugins ([ADR 0001](docs/decisions/0001-no-plugin-system.md)).

## Async architecture

GTK owns the main thread and every widget. Everything else runs on one tokio runtime, which code reaches only through `Tasks`:

- `spawn_task` for async work.
- `spawn_blocking_task` for a blocking call, such as writing a file.
- `spawn_owned` for a loop that stops when its handle is dropped.

A view starts work and gets the result back through `crate::runtime`. `crates/app/clippy.toml` refuses the ways around it. The rules for views are in [docs/state-management.md](docs/state-management.md#rules-for-every-view).

## The application

`TableProApplication` in `crates/app/src/application/` is one process per profile. A second launch hands its files to the running app and exits. A development build has its own application ID, so it runs beside the released app.

Every window gets the same `AppServices`: the drivers, open sessions, settings, storage, SSH, credentials and history.

- **Work that has to finish holds the process open.** A save, an export or a session that's closing takes a `ProcessHold`, so closing the last window doesn't cut it off.
- **Quit asks each window in turn** through its own close prompts. Never call `g_application_quit`, which skips them.

### Restoring sessions and opening files

`OpenSessions` records which sessions each window has open. With Restore Session on, the next launch opens the same windows and connects them again. Quitting freezes the record first, so closing the windows doesn't empty it.

A file from a file manager or the command line waits until the restore has read that record. Then:

- **A database file** opens in the window that already has it, in an empty window, or in a new one.
- **A SQL script** opens in a new editor tab of the window used last. It never runs by itself. With no SQL session open, the app asks where to open it.

## Windows and sessions

A `SessionWindow` holds one or more connections, each with its own `Workspace` ([ADR 0028](docs/decisions/0028-sessions-share-a-window.md)). With none open it shows a connection in progress, a failure, the setup guide or the list of connections.

- **One session per database.** A connection claims its key in `SessionRegistry` before it starts. Asking for it again brings the first window forward.
- **A workspace never changes its session.** Disconnect asks its close prompts, writes what the workspace shows, then closes the session.
- **All pickers share one list**, `SavedConnectionList`. It follows the store, so a change in one window shows in the others. Read a connection from it again by ID when a menu command runs.
- **The active project narrows the list.** `outline()` and `listed()` are the active project. `get`, `connections()` and `whole()` are every project ([core ADR 0067](../core/docs/decisions/0067-connection-projects.md)).
- **A notification names only the tab and the connection**, since it can show on the lock screen.

`WorkspaceShell` is what a window has once: the sidebar with its tree, the tab view, the header bars and the assistant. The session of the tab in front fills them. `Workspace` is what each session has: its sidebar model, its tabs, its banners and its assistant pane.

An export reads on a connection of its own and writes off the GTK thread. It writes to a temporary file and renames it at the end, so a stopped export leaves the old file as it was. That isn't possible for a symbolic link, a file with hard links or a folder that refuses the temporary file. The app then says the file is incomplete.

## UI architecture

Each view is a gtk-rs subclass. If it has a layout, that's a `.ui` file in `data/resources/ui/`. State is in its `imp` struct, and it reports through signals. [docs/state-management.md](docs/state-management.md) has the patterns and the names.

### Keyboard shortcuts

Every key is an entry in `ACCELERATORS` in `crates/app/src/application/accelerators.rs`. The entry's scope says who handles it:

| Scope | Handled by |
|---|---|
| Application | GTK, before the focused widget. Don't use a key that a text field or a list needs |
| Local | A `local_shortcut_controller` on one widget, such as the grid or the editor |
| Component | The component itself, such as the editor of a cell |
| Stock | GTK or libadwaita. A preset never changes these |

`application/keymap.rs` applies the shortcut preset ([core ADR 0058](../core/docs/decisions/0058-shortcut-presets-from-one-file.md)). It leaves out a key that GNOME, GTK or the editor already uses. A change applies right away to open windows and menus.

A new key also goes in `data/resources/builder/shortcuts-dialog.ui`. A test compares the two. To show a key in a menu, use `menu_item` or `show_key_of`, so it follows the preset.

### The data grid

Table tabs, query results and Redis keys all show rows in one `DataGrid`, in `crates/app/src/ui/data_grid/` ([ADR 0027](docs/decisions/0027-one-data-grid.md)). The rules that need no GTK are in `crates/app/src/services/grid/`.

- **A row on screen is a slot that gets reused.** Anything that acts later, such as a menu command or an editor, holds a `PinnedRow`. It stops working once the slot shows another row, so an edit can't land on the wrong one.
- **Every command is a `grid.*` action** with one enabled state. Menus, keys and buttons all use it.
- **A disabled action lets its key through** to the next widget.
- **The grid asks its tab** for what it can't do itself, such as sorting on the server, exporting or following a foreign key.

### Highlight rules

The grid owns the rules, in order. Each names a column by its name and its position among columns with the same name. A rule for a missing column stays until that column comes back.

`services/grid/highlight.rs` decides the colors from the full values, edits included. The first row rule that matches sets the row's color, and the first cell rule for a column wins over it. A screen reader is told about the highlight too.

## Driver layer

The core has the drivers, transports, TLS and sessions: [`../core/ARCHITECTURE.md`](../core/ARCHITECTURE.md#driver-layer). This is what's different on Linux.

### Trust

The system's trusted certificates are the distribution's. Inside Flatpak they're the runtime's, so a CA added on the computer with `update-ca-certificates` isn't seen there.

For a server with a private CA under Flatpak, set Encryption to **Verify full** and choose the CA's PEM file. Keep that file in your home folder: a file from elsewhere comes through the file chooser portal and can stop working when the portal drops its permission.

### Sessions on the desktop

`GNetworkMonitor` reports network changes. The app notices sleep by comparing two system clocks every 5 seconds while a session is open.

The sidebar and the editor's completion have to stay fast with tens of thousands of tables. They sort and search on a blocking thread and make objects only for the rows on screen. A test checks this with 50,000 tables ([docs/testing.md](docs/testing.md#large-catalog-case)).

The Schemas button chooses which schemas the sidebar lists. A banner says how many are hidden.

PostgreSQL and SQL Server describe one database per connection, so the connection's row lists the server's databases, and each one opens as a session of its own ([ADR 0060](docs/decisions/0060-a-servers-databases-are-listed-under-its-connection.md)).

Snippets come from the core's own set and from saved queries with a keyword ([ADR 0050](docs/decisions/0050-snippets-move-into-keyword-saved-queries.md)).

## Workspace tab system

All tabs are in one `AdwTabView`. `WorkspaceTab` has the kinds: SQL editor, structure, table, diagram and key. `TabFactory` builds every tab from a `TabSpec`, however it was opened.

A tab doesn't know about the others. It sends signals, the workspace adds the tab's ID and decides what to do. That's where a dropped table closes its tabs and a changed one reloads them.

Tab titles come from `resolve_tab_title`. A tab with something to lose shows an icon, and its title stays the same. The last 10 closed tabs can be reopened until you disconnect.

## Per-tab pending-change registries

Edits that aren't saved yet are kept outside the tab, so the close prompt and the save can read them without it:

| Registry | Holds |
|---|---|
| `ChangeTrackerRegistry` | Added, changed and deleted rows of a table tab |
| `StructureTrackerRegistry` | A table's definition as read, and your draft of it |

- **Both belong to one workspace.** CI refuses a `thread_local!` in `crates/app/src/services`, because it would share one window's unsaved edits with the others.
- **Rows save in the order they were edited**, so you can delete a row and add one with the same unique value.
- **A handle returns its own copy** and calls no GTK while it holds a borrow.
- **The structure tab saves the difference** between the definition and the draft. The engine's dialect turns that into statements ([ADR 0010](docs/decisions/0010-ddl-plans-and-table-definitions.md)).
- **A risky structure change is reviewed first**, and only the statements shown are run.

## Persistence

[docs/storage.md](docs/storage.md) lists every file and store. For the workspace's own files:

- **Each session's tabs are one JSON file** in `$XDG_STATE_HOME/tablepro/workspaces/`. The text of an editor tab is a file of its own. Writes wait 500 ms and run off the GTK thread.
- **Nothing is written before the old file has been read**, so new tabs can't replace ones that aren't restored yet.
- **A file that can't be read is kept.** The app writes nothing over it until the person picks Reset, which moves it aside. Drafts it may name are kept too.

Both connection lists use the order in `LibraryOutline`, and moving a connection goes through one `LibraryMove` ([ADR 0032](docs/decisions/0032-connection-list-tree.md)).

## MCP server

The core's `mcp` crate serves AI clients on `127.0.0.1` only ([ADR 0022](docs/decisions/0022-ai-assistant-and-mcp-server.md)). Every request needs the token from the keyring, which is checked before the body is read.

`services/mcp_service.rs` starts, stops and moves the server when its settings change. `GtkMcpHost` finds or opens the connection and shows the question about a write in that connection's window.

- The saved connections are read again for each call, so a new access level applies right away. A blocked connection looks as if it doesn't exist.
- A read runs on a read-only connection, and the engine confirms it's a single statement.
- A write runs on a session of its own, for that one statement.

## AI assistant

The core's `ai` crate talks to Anthropic, OpenAI and servers that work like OpenAI's, such as Ollama. It refuses to send a key over plain HTTP to another computer.

`services/ai_service.rs` runs the requests. `AssistantAccess` is the gate that every AI feature in a window goes through. It reads the connection's AI policy before each request and asks the person when the policy says so. What the app adds to a prompt about the database is table and column names, never rows.

## TablePro account

The core's `account` crate signs in through the browser, refreshes the license and checks it on this computer ([core ADR 0016](../core/docs/decisions/0016-tablepro-accounts.md)). `services/account_service.rs` runs it for the app. A company's `policy.json` can set the server ([ADR 0051](docs/decisions/0051-company-server-sign-in-and-the-policy-file.md)).

- Check a paid feature with `AppServices::feature_access` at the moment it's used, since a license can run out while the app is open.
- The keyring is opened only if `account.json` exists, so someone who never signed in isn't asked to unlock it.
- The Account page in Preferences is `ui/preferences_dialog/account_page.rs`. What it shows is worked out in `account_view.rs`, without GTK ([ADR 0038](docs/decisions/0038-account-page-and-license-ask.md)).

The request to support TablePro appears after a week of use, and only in a pause after a query that worked. The core decides when it's due ([ADR 0049](docs/decisions/0049-the-license-ask-stays-until-dismissed.md), [ADR 0057](docs/decisions/0057-support-tablepro-on-the-welcome-page-and-the-sidebar-header.md)).

### Share links

The Share commands open `ui/share_dialog/`. For each column the person keeps, masks or removes the values. The core finds columns that look personal and masks those from the start. The preview and the uploaded copy come from the same plan ([ADR 0046](docs/decisions/0046-share-links-and-the-tablepro-scheme.md), [core ADR 0028](../core/docs/decisions/0028-data-masking.md)).

A `tablepro://share` link opens its SQL in an editor tab, as a file would. It never runs by itself.

## Usage data

`services/telemetry.rs` sends usage events to PostHog. It works only in a build with `-Dposthog_key` and while Share Usage Data is on ([ADR 0039](docs/decisions/0039-usage-data.md)).

## Build & CI

Meson runs the build and Cargo compiles the Rust code ([ADR 0006](docs/decisions/0006-meson-cargo-build.md)). [CONTRIBUTING.md](CONTRIBUTING.md) has the commands, and [docs/testing.md](docs/testing.md#ci) the CI jobs. The app needs GNOME 50 or later ([ADR 0015](docs/decisions/0015-gnome-50-platform-floor.md)).

## Out of scope

- Plugins, and scripts that run inside the app.
- Other systems. Windows and macOS have apps of their own over the same core.
