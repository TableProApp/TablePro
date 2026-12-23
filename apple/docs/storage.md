# Where the Apple apps keep their data

Every store the macOS and iOS apps write, who owns it, and what it promises. Look here before you add or move a store, and update the row in the same pull request. The rules for writing one are in `.claude/rules/storage.md` and `.claude/rules/sync.md`.

"Local" means on this device only, never synced. Files are in the support directory unless the row says otherwise.

### The connection library

The core's `ConnectionStore` holds it, read once into memory and written whole on every change (core ADR 0010, slices 1b, 2 and 9). `ConnectionStorage`, `GroupStorage`, `TagStorage`, `ProjectStorage`, `SSHProfileStorage`, `CredentialProfileStorage` and `ConnectionListPreferences.favoritesOrder` share it through `CoreLibraryStore` on `CoreStoreHost`.

| Data | Store | Owner |
| --- | --- | --- |
| Every connection field, groups, tags, favourites and their order, projects, SSH and credential profiles | `Core/connections.json` | `CoreLibraryStore` |
| The previous stable's copy, written after every core write | `connections.json`, `credentialProfiles.json`, UserDefaults `com.TablePro.groups`, `.tags`, `.projects`, `.sshProfiles`, `.connectionList.favoritesOrder` | `LegacyLibraryMirror` |
| What the mirror last left on each side, and whether the core holds the profiles yet | UserDefaults `com.TablePro.library.mirrorRecord`, `.library.profilesInCore`, local | `LegacyLibraryMirror` |
| Copies of a core file kept aside: `.untrusted-<time>`, `.replaced-<time>`, `.corrupt-<seconds>`, and the pre-upgrade `.v<version>-<seconds>` | beside `Core/connections.json`, local | `CoreLibraryStore`, the core's `rebuild_library` |
| Connection secrets | Keychain, the items earlier builds read | the database and SSH passwords and the key passphrase through `ConnectionKeychainSecrets`; every other secret `ConnectionStorage` |
| Integrity tags, and whether a file ever had one, so a deleted tag reads as modified | `<file>.hmac` beside each file; Keychain `com.TablePro.connectionStoreStamped.<sha256 of path>`, local | `ConnectionStoreIntegrity` |
| Library writes the core commits itself, a sync pull's among them, sealed | `Core/connections.json.written`, local | the core, through `CoreStoreHost` |
| The legacy files' last save, restored when the file no longer parses; the damaged one, which the next one replaces; and records this build cannot read, added to and never replaced | `<file>.backup` with its `.hmac`, `<file>.unreadable`, `<file>.unreadable-records`, local | `IntegrityStampedFileStore` |
| Whether plugin secure fields moved into the Keychain | UserDefaults `com.TablePro.pluginSecureFieldsMovedToKeychain`, local | `ConnectionStorage` |
| Whether Local only secrets were copied to device-only items, and iCloud Keychain copies still to remove at launch | UserDefaults `com.TablePro.localOnlySecretsKeptOnDevice`, `.localOnlySyncedCopiesPendingRemoval`, local | `ConnectionStorage` |
| The provider this Mac's secrets follow (core ADR 0054, Providers) | UserDefaults `com.TablePro.keychainProvider`, `.keychainDeviceCopiesAdded`, `.keychainRemovedBeforeDeviceCopies`, local, cleared when the Mac leaves TablePro Sync | `KeychainProviderFollower`, read by `KeychainHelper` |
| The active project | UserDefaults `com.TablePro.connectionList.activeProjectId`, local | `ConnectionScope` |
| Connections opened from a file or link and never saved, whose view state, tabs and table files the next launch removes once no window holds them | UserDefaults `com.TablePro.connections.transientIds`, local | `TransientConnectionLedger`, swept by `PostLaunchWork` |

- **A launch that finds the previous stable's stores changed while the core's was not reads the library back from them.** A core file without TablePro's tag loses to them when they verify; any other mismatch keeps the core's and writes them again. A changed store that does not read stops every write. An entry the mirror cannot decode, and the previous stable's copy of a profile the core holds unread, stay as they were.
- **A core file a newer build wrote is never moved or written over.**
- **A write over a file that changed since the store read it is refused.** The core's store takes the verdict of the `connections.json` it was read from. Only a user's connection save tags an untagged library again, never a group, tag, favourites or sync write. A file read again after a sync pass is tagged only when the core reports that write as its own, made over a file this Mac tagged or over another such write; the reports are acknowledged only after the tag, so a stop between the two hands them over again.
- **A save that moves secrets out drops the old backup, the damaged file and the copies kept aside first**, or writes nothing.
- **A credential profile keeps a seal of its own** over its id and password mode (`Core/connections.json.credential-profiles.hmac`). No save establishes it, and a profile without it never runs its password command.
- **A profile a pull removed hands its settings and secrets to the connections here still using it** before its items go (`ConnectionStorage.readCoreWrites`). The core takes out the Keychain items of a profile a write removes, through `CoreStoreSecrets.deleteProfile`.
- **A `projectId` no project holds is kept and reads as no project.** Every library write names the whole project list. A view of scoped data reloads on `ConnectionScope.scopedSetChanged` and on nothing else.
- **On TablePro Sync a secret is this Mac's own item and the iCloud Keychain item stays.** Once every iCloud item has a copy here, a read never falls back to one, and no read or copy brings back a secret removed here before then.
- `pluginSecureFieldsMovedToKeychain` is set only when every field moved and the save succeeded. A connection's `origin` is never synced or exported. A transient connection is never recorded while the library failed to load.

### Queries, history and favourites

| Data | Store | Owner |
| --- | --- | --- |
| Query history, with plan and Rewind snapshots | SQLite FTS5 `query_history.db`, which Insights and the previous stable read | `QueryHistoryStorage`, kept with the core by `QueryHistoryCoreMirror` |
| What the history and the core last agreed on, and deletions the core has not taken yet | Tables `core_mirror`, `core_mirror_deleted`, `core_mirror_meta` in `query_history.db`, local | `QueryHistoryCoreMirror` |
| Saved queries and their folders (synced) | SQLite `sql_favorites.db` | `SQLFavoriteStorage` through `SQLFavoriteManager` |
| Whether that store replaced a damaged file and waits for a full fetch, so the previous stable's push treats it as unreadable | Table `sync_refill` in it, dropped once that build's full fetch applied | `SQLFavoriteStorage` |
| Favorite tables, favorite databases with their environment, table folders (synced) | UserDefaults; `com.TablePro.favoriteDatabases`; one document per connection under `com.TablePro.tableFolders.` | `FavoriteTablesStorage`, `FavoriteDatabasesStorage`, `TableFolderStorage` |
| The core's copy of all of these, under the Mac's ids (core ADR 0010, slices 3 and 9) | SQLite `Core/state/saved_queries.db`, `Core/state/history/history.db` | `CoreHistoryDatabase`, copied by `CoreMirror` |
| What a Swift store and the core's copy last agreed on, a digest per record and per field | UserDefaults `com.TablePro.coreMirror.*`, each with its `.fields`, local | `CoreMirror` |
| Query tab edit history: 50 versions a tab, 30 days or the shorter Query History window; purged with the connection and by Clear History | SQLite `query_tab_versions.db`, local | `QueryTabVersionStorage` |

- **A record one side changed goes to the other.** One both changed takes each side's changed fields, the Swift store's where both changed one, and is compared whole when an older build moved its digest since (core ADR 0105). One the core refused keeps its last agreement and goes again. A collision the core settles (ADR 0052) is written back and marked dirty.
- **The person's deletion or clear of history leaves a tombstone in the core so it syncs; a retention pass removes without one.** It reports a failure while the core still holds what went. A run leaves the core only when it left the Mac's store after both held it, and a damaged history file takes its agreement table along, so the core keeps its runs.

### Settings and view state

| Data | Store | Owner |
| --- | --- | --- |
| Preferences | UserDefaults | `AppSettingsStorage`, `AppSettingsManager` |
| Editor and grid fonts; appearance mode | UserDefaults, local | `TypographySettings`, `AppSettingsManager.appearanceMode` |
| Dock icon for the current Mac user | UserDefaults `com.TablePro.settings.dockIcon`, local | `AppSettingsStorage` saves the choice. `TableProDockTile` reads it at login or when pinned and listens for changes while loaded. |
| Light and dark theme ids (synced, category `appearance`) | UserDefaults | `AppearanceSettings` |
| User themes (synced) | JSON, one file per theme | `ThemeCatalog` (`.claude/rules/theme.md`, Sync) |
| Tab state | JSON | `TabPersistenceCoordinator`, `TabDiskActor` |
| Reopen Last Session; `LastOpenConnections.json` holds only the ids that reconnect, for older builds | `LastSession.json`, `LastOpenConnections.json` | `LastOpenConnectionsStorage` |
| Filter defaults and presets; per-table filters | UserDefaults; JSON, one file per table | `FilterSettingsStorage`, `FilterPresetStorage` |
| Generate Rows settings; sidebar filters; recent tables; history drawer; dashboard tiles; routine debugger options; toolbar arrangement | UserDefaults, local | `RowGenerationSettingsStore`, `DatabaseTreeFilterStorage`, `RecentTablesStore`, `HistoryPanelPreferencesStorage`, `ServerDashboardTileStorage`, `RoutineDebugOptionStore`, `MainWindowToolbar` |
| Table Health history, per connection | JSON under `TableHealth/`, local | `TableHealthHistoryStorage` |
| Module on or off | UserDefaults, local | `AppModuleSettings` |
| A module's default on this Mac, for one that was core before: on when an earlier build ran here, restored by Reset All Settings | UserDefaults `com.TablePro.modules.<id>.default`, local | `AppModule.recordDefaults`, called first in `applicationWillFinishLaunching` |
| Whether the setup guide ended here. The older `com.TablePro.settings.hasCompletedOnboarding` is read only by `hasLaunchedBefore()` | UserDefaults `com.TablePro.settings.setupGuideSeen`, local | `AppSettingsStorage`, written by `SetupGuidePresenter.guideDidClose()` |
| Reopen the last session once after Relaunch to Update, cleared by the next launch | UserDefaults, local | `AppRelauncher` |
| The AI model catalog last accepted, used over the bundled copy when its `generated` is newer | `AIModels/models-v1.json`, `AIModels/URLCache`, local | `AIModelReference` |

### Trust, account and tokens

| Data | Store | Owner |
| --- | --- | --- |
| Trusted external links (loopback only) | UserDefaults | `ExternalConnectionTrustStore` |
| Highest plugin manifest `serial` accepted, so an older signed manifest is refused | UserDefaults, local | `RegistryManifestVerifier` through `RegistryClient` |
| Approved environment variable references, per connection, names and destination digest | UserDefaults, local | `ConnectionApprovalStore.envVarReferences` |
| Approved sign-ins with this Mac's own credentials (Entra, AWS, Google, Kerberos, `~/.pgpass`), per connection, field values and destination digest | UserDefaults `com.TablePro.localCredentialApprovals`, `.localCredentialApprovalsMigrated`, local | `ConnectionApprovalStore.localCredentials` |
| Snowflake SSO and MFA tokens, per host and user. A bare account's `NAME.USER` item stays for 0.83.1, which reads only that key | Keychain, local | `SnowflakeTokenCache` |
| TablePro account: the device, the entitlement, the chosen server, a company server's license and keys | `Account/account.json`, local | the core's `tablepro-account` through `AccountServices` |
| The account's refresh tokens, one item per company server beside tablepro.app's | Keychain `com.TablePro.account.refreshToken`, local | the core through `KeychainHostSecrets` |
| The entitlement builds before the core kept, read once when `account.json` is missing | `Account/entitlement.jwt` | the core (`legacy_entitlement_file`) |
| A license key an older build stored, and the digest of one the server refused | Keychain `com.TablePro.license.key`, UserDefaults `com.TablePro.license.setAside` | `StoredLicenseKey` |
| Team Library, per server and account (`/v2/sync` team scopes, never iCloud) | the core's Team Library store and service state file (core ADR 0054) | the core through `TeamLibrary`; the files 0.88 and 0.89 kept are read once by `TeamLibraryLegacyImport` |

- **A quit keeps Team Library's unsent edits.** Sign Out asks, then deletes it all once signed out. An involuntary sign-out keeps it for the same account, and another account's sign-in deletes it. An earlier build's files stay until the core took them.

### iOS

Files are in `TableProMobile/` in Application Support.

| Data | Store | Owner |
| --- | --- | --- |
| The connection library, as on the Mac | `Core/connections.json`, local | the core through the iOS `CoreLibraryStore`, passwords through `ConnectionKeychainSecrets` |
| The previous stable's copy (core ADR 0054, Downgrade mirror) | `connections.json`, `groups.json`, `tags.json`, each with `.backup` and `.unreadable`, local | `LegacyLibraryMirror` over `LibraryFile` |
| What the last complete write left on each side | UserDefaults `com.TablePro.library.mirrorRecord`, local | `LegacyLibraryMirror` |
| Profile links dropped before a pull showed them gone, and SSL `require` an older build stored, either the Mac's Preferred or Required until a pull says which | `ssh_profile_unlinked`, `tls_mode_unsettled` in `Core/connections.json`, never synced | `LibraryRecordMapping` through `CoreLibraryStore` |
| The bookmark of a file opened from outside the app, per connection | UserDefaults `com.TablePro.fileBookmark.<id>`, `.fileBookmarkPath.<id>`, local | `FileBookmarkStore` |
| TablePro account | `Account/account.json`, local, kept out of backups | the core's `tablepro-account` through `AccountModel` |
| The account's refresh tokens and the device ID, 32 random bytes made once | Keychain `com.TablePro.account.refreshToken`, `com.TablePro.account.deviceID`; this device only, after first unlock, in the app's own access group, not the widget's | the core through `KeychainHostSecrets`, `AccountDeviceID` |
| What an MDM sets (core ADR 0055) | UserDefaults `com.apple.configuration.managed`, written only by the MDM | `ManagedAppConfiguration` |

- The library is read once from the previous stable's files when it is missing, no longer parses (set aside as `Core/connections.json.unreadable`), or those files changed since the last complete copy. A newer build's file is never written over, and a stored value iOS has no case for stays while iOS reads it as the same.
- A save that moves secrets out first drops the old copy and the damaged file, or writes nothing. A record this build cannot read stays in its file, and its id keeps its Keychain items, files and preferences.
- `fileBookmarkPath` holds the bookmark with the path the connection named, used only while it matches `fileBookmark`, which the previous stable reads alone. A connection that names another path asks for the file again.

## Sync

Everything here is on this device only, never synced. UserDefaults keys start with `com.TablePro.sync.`. The metadata's owner is `LegacySyncMetadataMirror` on the Mac and `SyncMetadataStorage` on iOS, through `IOSSyncCoordinator` and `AppState`.

| Data | Store | Owner |
| --- | --- | --- |
| The core engine's iCloud state, one file per iCloud account: bases with their system fields, standing, held and deferred sets, the change token, and what the downgrade mirror last wrote | `sync/icloud/<digest>.db` under the state directory of the core over `TablePro/Core` in Application Support | the core's `tablepro-sync` through `SyncEngineHost`, on `CoreStoreHost` |
| The iCloud account whose state file the engine used last, handed back when it next opens so a switch made while the app was closed removes that account's file | `engineICloudAccount` | `SyncEngineHost` |
| The engine's device items (core ADR 0054, Integrity and freshness): device, account and reset keys after first unlock; each state file's MAC key, anchor root and checkpoints only while a passcode is set, after first unlock on a device with none. Locked or unreadable is an error, never a missing item | Keychain service `com.TablePro.sync.device`, data protection keychain, this device only, never synchronizable | the core through `KeychainDeviceStore` (both apps) |
| The Swift engine's metadata in the previous stable's format: the change token, dirty and tombstone keys, readable record types, account and zone state, and each record as last agreed | the `com.TablePro.sync.*` keys, `SyncRecordCache/` in the support directory | the metadata's |
| Whether each connection takes part in sync, by id, so one the store can no longer read keeps the standing it last had | `connectionsKnownToSync`, `connectionsKeptOffSync` | the metadata's |
| Records a pull changed while this device's copy could not be read, fetched by id by a build that reads it, and ones it deleted while the copy's standing was unknown | `changesHeldForUnreadableCopies`, `deletionsHeldForUnreadableCopies`, cleared with the metadata and on an account switch | the metadata's |
| iOS: unread copies a pull deleted, removed by the next save of their file | `removalsPendingForUnreadableCopies`, cleared the same way | the metadata's |
| Deletions the server reported for a category that is off, applied when it is next read | `deferredDeletions` | the metadata's |
| The iCloud account the CloudKit change subscription was last saved for; cleared when sync turns on, on Upload Again, when the data is found removed, and when an activation brings a change no notice announced | `subscribedAccountId` | `SyncMetadataStorage` through `SyncPushChannel` |
| What a settings pull sent that this Mac's stores could not keep as sent, returned to the engine as sent until this Mac edits it and offered to the stores once by each newer build; at most 512 categories and 4 MiB | `SyncSettingsKept.json` in the support directory | `HostSettingsCatalog` |
