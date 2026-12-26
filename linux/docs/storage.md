# Storage

The app's data goes to the store its shape calls for. The core's `storage` crate owns the stores and the calls that write private files; the app crate's workspace, column-width and filter files go through those same calls in `tablepro_storage::fs`. The stores that come from the desktop, GSettings and the Secret Service, are in `tablepro-linux-platform` (`crates/platform`).

| Data | Backend | API |
|---|---|---|
| Saved connections, with their SSH and credential profiles | JSON file | `ConnectionStore` |
| Database passwords, SSH passwords and key passphrases | `oo7`: the host's Secret Service, or the Secret portal inside Flatpak | `SecretStore`, read at each connect by `KeyringCredentials` |
| The TablePro account's refresh tokens, one per sign-in | the same keyring, or memory alone when none answers | `SecretStore` through the app's `KeyringRefreshTokens`, a `tablepro_account::RefreshTokenVaults` |
| The account's device ID and last entitlement, or an imported offline file | JSON file | `tablepro-account` ([core ADR 0016](../../core/docs/decisions/0016-tablepro-accounts.md), [ADR 0038](decisions/0038-account-page-and-license-ask.md)) |
| The usage data's anonymous ID and what it sent once | JSON file | `Telemetry` in the app crate ([ADR 0039](decisions/0039-usage-data.md)) |
| Preferences and window geometry | `gio::Settings` | `AppSettings` |
| Query history | SQLite, `history/history.db` | `QueryHistory` |
| Saved queries with their folders and keywords, favourite tables and databases, and table folders | SQLite, `saved_queries.db` ([core ADR 0017](../../core/docs/decisions/0017-favourites.md)) | `SavedQueryDatabase`: `SavedQueries`, `SavedQueryFolders`, `Favourites`, `TableFolders` |
| Team Library items, one file per server and account | JSON file | `TeamLibraryStore` |
| Editor tab text | one file per tab | `DraftStore` |
| Open tabs, open sessions, column layouts, filters, highlight rules | JSON files the app crate writes | `WorkspaceStore`, `OpenSessions`, `crates/app/src/persistence/` |

[Where files go](#where-files-go) has the paths.

## Passwords in the keyring

`SecretStore` (`tablepro_linux_platform`) is the app's `SecretVault`: `store`, `load`, `relabel`, `delete_kind` and `delete_connection`, keyed by connection id and `SecretKind`, with the secret as a `SecretString`. It is also the app's `SecretItems`, which holds the MCP access token and the AI providers' API keys and labels them through the app's `SecretItemLabeler`.

Backed by the [`oo7`](https://crates.io/crates/oo7) crate ([ADR 0004](decisions/0004-libsecret-secret-storage.md)). Outside Flatpak it talks to the host's Secret Service over D-Bus, which GNOME Keyring and KWallet both implement. Inside Flatpak it keeps the items in oo7's encrypted file keyring in the sandbox, at the path and with the key oo7's own `Keyring::new` uses, so items saved by earlier builds still read. The store asks the Secret portal for that key itself, so it can limit the wait and zero the key after use. A refused request is `Locked`, a cancelled one `UnlockDismissed`; the Response gives no reason, so a missing login keyring also reads as locked. The unlock prompt the portal's backend shows has no time limit, and the store waits up to five minutes for an answer. Without the portal, the store reports `PortalUnavailable` rather than trying the Secret Service, which the sandbox cannot reach anyway.

The file keyring is written whole on every change. When a write fails, oo7 0.7 drops the replaced item from memory, so the store stops using that handle and reopens the keyring from disk on the next call. The item on disk keeps its old password and label.

Notes:

- Schema name: the application id plus `.Password`, so `app.tablepro.TablePro.Password` for an installed build and `app.tablepro.TablePro.Devel.Password` for a development one. Neither reads the other's secrets. Attributes: `xdg:schema`, `connection-id` and `kind` (`db_password`, `ssh_password`, `ssh_passphrase`).
- The MCP server's access token is one item of its own, with `xdg:schema` and `kind` `mcp_token` and no `connection-id`, so deleting a connection never matches it. It is made on the server's first start and replaced from Preferences.
- Each AI provider's API key is one item, with `xdg:schema`, `kind` `ai_api_key` and `provider` (`anthropic`, `openai` or `openai-compatible`) and no `connection-id`. Preferences > AI stores and removes it; the assistant reads it before each request.
- Each sign-in's refresh token is one item, with `xdg:schema`, `kind` `account_sign_in_token`, `sign_in` the core's 16-hex `SignInKey` of the server and the account file, and no `connection-id`, so a company server's token never lands in tablepro.app's ([ADR 0051](decisions/0051-company-server-sign-in-and-the-policy-file.md)). The server rotates it on every refresh, and each one replaces the item. Sign-out deletes it. Builds before 0051 kept one item, `kind` `account_refresh_token`; tablepro.app's sign-in moves it to its own item on its first load and deletes it. When no keyring takes it, it lives in memory until the app quits and the next launch starts signed out; the item the keyring held before is deleted then, since the server refuses a rotated token.
- Labels name the kind and the target, for example `TablePro database password for app@db.example.com:5432/shop`, so the item is identifiable in Seahorse on a host install. Under Flatpak the items sit in the app's own file keyring.
- The store unlocks the keyring and the item before reading. A locked keyring otherwise looks exactly like a connection with no saved password.
- Failures are typed (`SecretError`): a dismissed prompt, a locked keyring, a missing service, a missing portal and a bad encoding each get their own message and their own next step.
- With no Secret Service on the host, or no Secret portal inside Flatpak, the store reports `ServiceUnavailable` or `PortalUnavailable` and the UI prompts at connect time. The app never writes passwords to a plain file as a fallback.
- Never log a password, ever. Wrap them in `secrecy::SecretString` from the `secrecy` crate before they leave the storage layer.

### When the keyring cannot supply a secret

`KeyringCredentials` reads each secret at every connect. What happens when
it cannot depends on whether someone is there to answer:

- A connect the user started, and the connect dialog's Test, run attended.
  A secret that is not stored, or that a locked or missing keyring cannot
  give, is asked for in a dialog over the window. A missing Secret Service
  or portal offers no Remember switch, since nothing could keep it.
- An SSH key with no stored passphrase is left to ssh, which asks through
  the same prompts at the hop that needs it.
- A secret typed with Remember on is stored only once the login it was
  typed for works. A store the keyring refuses is reported in a toast, and
  the connection stays open.
- A login the server refused offers Enter Password on the failed page. That
  retry passes `CredentialDemand::reenter`, which asks again without reading
  the keyring's copy, the one just refused.
- A secret typed for a session that the keyring does not hold, because
  Remember was off or the keyring refused it, is the one that session's
  reconnects use (`KeyringCredentials::keeping_session_secrets`). Otherwise a
  reconnect would log in with the stored copy the server refused.
- Background reconnects run unattended and never ask. A missing secret parks
  the session until the user presses Try Again, which runs attended.
- A typed secret lives in a `SecretString`, and the prompt clears its rows
  as it hands the answer over.

## Deleting a connection

`ConnectionDeletion::run` removes a saved connection in an order that
leaves nothing unreachable behind when a step fails:

1. The keyring secrets. If the keyring refuses, nothing else runs and the
   entry stays: an entry with no secrets only asks for them again, while a
   secret with no entry is orphaned in the keyring.
2. The entry in `connections.json`.
3. Everything kept for it: column layouts, filters, highlight rules, the saved tabs with any
   copy Reset moved aside or an upgrade kept, the editor drafts
   (`WorkspaceStore::purge`), the saved queries, and the query history when
   the user turned that on. A
   failure here is reported and does not bring the entry back.

A connection open or connecting in a window is not deleted; the dialog
offers that window instead. It asks once, in that one dialog. The delete
claims the connection's key while it runs, so a connect started meanwhile
from a picker that still lists it is refused. Every picker follows the list
the store publishes, so the row goes from each once the entry is removed,
and a menu still open on it finds no connection and does nothing.
The purge waits for the drafts a just-closed workspace is still writing
(`WorkspaceStore::writes_in_flight`). The window holds the process until the
delete ends, as it does for every other write to the connection list.

## Where files go

`tablepro_storage::StoragePaths` resolves every directory once at startup
through GLib, so the app agrees with the rest of the desktop about the
[XDG base directories](https://specifications.freedesktop.org/basedir-spec/basedir-spec-latest.html)
and their fallbacks. Under Flatpak they resolve inside the sandbox, and
nothing reaches outside it.

| Accessor | Path |
|---|---|
| `connections_file()` | `$XDG_CONFIG_HOME/<dir>/connections.json` |
| `column_layouts_file()` | `$XDG_CONFIG_HOME/<dir>/column_layouts.json`: each table's column layout (order, hidden columns, widths the user set) |
| `filter_settings_file()` | `$XDG_CONFIG_HOME/<dir>/filter_settings.json`, version 2: each table's filter, and the schemas each connection's sidebar lists, per database. Version 1 had no sidebar filters |
| `highlight_rules_file()` | `$XDG_CONFIG_HOME/<dir>/highlight_rules.json`: ordered rules for each table |
| `history_folder()` | `$XDG_STATE_HOME/<dir>/history`: the query history with its WAL, its shared memory file and its upgrade copies, and nothing else |
| `history_database()` | `$XDG_STATE_HOME/<dir>/history/history.db`: the query history |
| `saved_query_database()` | `$XDG_STATE_HOME/<dir>/saved_queries.db`: saved queries, their folders, favourites and table folders |
| `workspaces_dir()` | `$XDG_STATE_HOME/<dir>/workspaces`: one file per session, and `open-sessions.json`: the sessions open at the last quit as `windows`, one list of keys per window, windows in the order of their first recorded session and keys in the order each window adopted them |
| `drafts_dir()` | `$XDG_DATA_HOME/<dir>/drafts` |
| `snippets_dir()` | `$XDG_DATA_HOME/<dir>/snippets`: the SQL editor snippets earlier builds read, which one launch copies into saved queries and nothing reads after ([ADR 0050](decisions/0050-snippets-move-into-keyword-saved-queries.md)) |
| `crashes_dir()` | `$XDG_STATE_HOME/<dir>/crashes`: crash reports ([error-handling.md](error-handling.md#crashes)) |
| `telemetry_file()` | `$XDG_STATE_HOME/<dir>/telemetry.json`: the usage data's random `anonymous_id`, the account PostHog knows the install as (`identified`), the day `app_opened` last went out (`opened_on`) and the events sent once per install (`sent_once`). Written only by a build with a PostHog key, once the user shares usage data |
| `account_file()` | `$XDG_STATE_HOME/<dir>/account.json`, version 1: the `device_id` this machine has on the TablePro account, the last `entitlement` token, which is signed and verified again on read, and the `account_id` it names, kept once the token expires so an offline file of another account is still refused. `offline_only` marks an offline file imported with no sign-in: the launch then never opens the keyring, and a file that no longer verifies is removed. A file of another version reads as empty, and the device is registered again. Sign-out removes it. Without it, a launch never opens the keyring for the account |

`<dir>` is `tablepro` for an installed build and `tablepro-devel` for a
development one, so `cargo run` never writes over an installed build's
files. `StoragePaths::under(root, ..)` builds the same layout under a
temporary root, which is how the tests stay off the developer's own data.

## App preferences with `gio::Settings`

`data/app.tablepro.TablePro.gschema.xml.in` holds every app-wide preference, the window geometry and the newest release that has run. Meson installs it to `$datadir/glib-2.0/schemas` and compiles it; see [ADR 0007](decisions/0007-gsettings-preferences.md).

The schema id is the application id and the path follows it: `app.tablepro.TablePro` at `/app/tablepro/TablePro/` for an installed build, `app.tablepro.TablePro.Devel` at `/app/tablepro/TablePro/Devel/` for a development one. Neither reads the other's settings.

| Key | Type | Default | Range |
|---|---|---|---|
| `window-width` | `i` | `1200` | 360 to 32767 |
| `window-height` | `i` | `760` | 294 to 32767 |
| `is-maximized` | `b` | `false` | |
| `sidebar-width` | `d` | `280` | 220 to 1200, in sp: the most the sidebar takes |
| `default-page-size` | `u` | `1000` | 100 to 100000 |
| `show-alternate-rows` | `b` | `true` | |
| `show-row-numbers` | `b` | `true` | |
| `grid-use-system-font` | `b` | `true` | |
| `grid-font` | `s` | `Monospace 10` | |
| `show-invisible-characters` | `b` | `true` | |
| `grid-wrap-text` | `b` | `false` | What a new tab's grid opens with; an open tab keeps its own |
| `auto-show-inspector` | `b` | `false` | |
| `filter-mode` | `s` | `rules` | rules, typed; what a table tab's filter was last switched to |
| `row-copy-format` | `s` | `rows` | rows, rows-headers, json, csv, csv-headers, markdown |
| `default-sort` | `s` | `none` | `none`, `primary-key`, `first-column` |
| `default-sort-direction` | `s` | `ascending` | `ascending`, `descending` |
| `date-format` | `s` | `iso` | iso, iso-date, us-long, us-short, eu-long, eu-short; display only, copy and export retain original values |
| `grid-row-height` | `s` | `normal` | compact, normal, comfortable, spacious |
| `null-display` | `s` | `NULL` | Displayed as at most 20 characters, without control characters; blank uses NULL |
| `confirm-bulk-delete` | `b` | `true` | |
| `restore-session` | `b` | `true` | |
| `show-system-databases` | `b` | `false` | Whether the sidebar lists the databases a server keeps for itself ([ADR 0060](decisions/0060-a-servers-databases-are-listed-under-its-connection.md)) |
| `active-project` | `s` | empty | The id of the project the lists show; empty, or an id no project has, is All Connections ([core ADR 0067](../../core/docs/decisions/0067-connection-projects.md)). Per device, never in `connections.json` |
| `last-seen-version` | `s` | empty | |
| `snippets-moved` | `b` | `false` | Set once the snippets folder's files are saved queries ([ADR 0050](decisions/0050-snippets-move-into-keyword-saved-queries.md)) |
| `share-usage-data` | `b` | `true` | |
| `usage-days` | `u` | `0` | |
| `last-usage-day` | `s` | empty | `YYYY-MM-DD` |
| `license-ask-day` | `s` | empty | `YYYY-MM-DD` |
| `mcp-server-enabled` | `b` | `false` | |
| `mcp-server-port` | `u` | `23508` | 1024 to 65535 |
| `ai-provider` | enum | `none` | `none`, `anthropic`, `openai`, `openai-compatible` |
| `ai-anthropic-model` | `s` | `claude-opus-5-5` | |
| `ai-openai-model` | `s` | empty | |
| `ai-compatible-model` | `s` | empty | |
| `ai-compatible-url` | `s` | `http://localhost:11434/v1` | |
| `ai-inline-suggestions` | `b` | `false` | |
| `connect-dialog-driver` | `s` | `postgres` | |
| `save-query-history` | `b` | `true` | |
| `history-retention-days` | `u` | `30` | 0 to 365 |
| `query-timeout-secs` | `u` | `60` | 0 to 3600 |
| `use-system-font` | `b` | `true` | |
| `custom-font` | `s` | `Monospace 12` | |
| `style-scheme` | `s` | `Adwaita` | |
| `vim-keybindings` | `b` | `false` | |
| `csv-null-to-empty` | `b` | `true` | |
| `csv-line-break-to-space` | `b` | `false` | |
| `csv-header-row` | `b` | `true` | |
| `csv-sanitize-formulas` | `b` | `false` | |
| `csv-delimiter` | enum | `comma` | comma, semicolon, tab, pipe |
| `csv-quote` | enum | `if-needed` | always, if-needed, never |
| `csv-line-break` | enum | `lf` | lf, crlf, cr |
| `csv-decimal` | enum | `period` | period, comma |

`tablepro_linux_platform::AppSettings` wraps it in typed accessors:

```rust
pub fn open(schema_id: &str) -> Result<Self, SettingsError>;
pub fn gio(&self) -> &gio::Settings;
pub fn default_page_size(&self) -> u32;
pub fn query_timeout(&self) -> Option<Duration>;
pub fn editor_font(&self) -> EditorFont;
pub fn csv_options(&self) -> CsvOptions;
pub fn window_geometry(&self) -> WindowGeometry;
```

Three points worth knowing:

- `gio::Settings::new` aborts the process when the schema is missing, so `open` looks the id up through `SettingsSchemaSource::default()` first and returns `SettingsError::SchemaNotFound`.
- A `<range>` makes GSettings refuse an out-of-bounds write. `AppSettings` surfaces that refusal as `SettingsError::Write` rather than silently storing it.
- `query_timeout()` returns `Option<Duration>`; zero seconds means no timeout, and the type says so.

Preference rows bind straight to the schema with `settings.gio().bind(key, &row, prop)`, so a change reaches every open view through `changed::<key>` without a save step.

High-churn keyed data stays in files: column layouts, per-table filters, highlight rules and workspace tabs are unbounded maps, which is not what GSettings is for.

## Table state

Column layouts, filters and highlight rules use the session identity from `WorkspaceFileName`: a saved connection UUID, that UUID plus a digest of the sibling database name, or a digest of the canonical file URI. Existing saved UUID keys keep their spelling. A schema and table name complete the key. Opening a file again uses the same key; tables with the same name in different databases stay separate. Deleting a saved connection also removes its sibling database keys.

`StateFile` holds these small versioned documents in memory and writes the latest snapshot through the core's `LatestWinsWriter` and `write_document_blocking`. `flush` waits for a write attempt and returns its failure. A failed write keeps the latest state in memory. Each window shows a notice with Try Again, which writes that latest state again. A successful write dismisses the notice. Closing the last window waits until every pending settings edit is saved. It checks again after workspace prompts, so concurrent window closes cannot skip the check. If local changes cannot be saved, it offers Try Again, Keep Open or Close Without Saving. Consent to close without saving applies only to the settings revision shown. Newer or unreadable files stay protected and offer no write retry. An untouched protected file does not prevent closing.

Highlight rules are restored before the table grid starts reporting edits. A query result has no table identity, so its rules live only until the next run. The grid behavior is in `../ARCHITECTURE.md`, Highlight rules.
