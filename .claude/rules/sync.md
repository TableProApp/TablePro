---
paths:
  - "apple/TablePro/Core/Sync/**/*"
  - "apple/TablePro/Core/**/*Sync*.swift"
  - "apple/Packages/TableProCore/Sources/TableProSyncTransport/**/*"
  - "apple/CloudKit/**/*"
  - "apple/TableProMobile/TableProMobile/Sync/**/*"
  - "apple/Packages/TableProCore/Sources/TableProSync/**/*"
---

# Sync

The library, its mirrors and every other store: `.claude/rules/storage.md`, which also holds the rule that a format stays readable by the previous stable. A theme's record: `.claude/rules/theme.md`, Sync.

- **A synced CKRecord type or field reaches CloudKit Production before anything writes it.** Both apps pin the container to Production, where nothing is auto-created, and CloudKit rejects a whole record that carries an undeclared field. Write fields only through `record.fields(SomeSyncField.self)`, never `record["..."]`. To ship one:
  1. Add it in Development and deploy to Production in the Console.
  2. Run `apple/scripts/export-cloudkit-schema.sh`, and commit `apple/CloudKit/production-schema.ckdb` and the core's copy the script writes beside it.
  3. Add it to the matching `verifiedInProduction` and mark it deployed in the core's registry (`core/crates/records/src/cloudkit/registry.rs`).
- **Never edit that snapshot by hand.** `ProductionSchemaParityTests` checks code against it in both directions, not against the server; `export-cloudkit-schema.sh --check` compares it with Production. A tag's `app` job runs `--check-deployed`, which fails only on what the snapshot has and Production lacks.
- **iCloud runs on the core engine** (core ADR 0054, The Apple apps on the engine). The engine owns bases, standing, held and deferred sets, merges, retries and the change token, and its rules for unreadable records, Local only connections, categories that are off, full fetches and removed zones are the core's (0054, Rules for both providers). `SyncProviderCoordinator` only decides whether iCloud runs and asks for passes; `CloudKitCoreTransport` maps CloudKit and decides nothing.
- **Journal after the write.** Each store the Mac still keeps in Swift calls `SyncHostJournal.recorded` with the ids its write saved and removed, once the write landed. The engine's diff decides what goes up, so a missed call only delays a push (0054, The engine; 0060). A store never marks a record dirty or tombstoned itself.
- **Pulled records reach the app through `SyncPassFollower`.** After each pass of the open service, whatever its provider and however it opened, it reads back every store the engine writes: the library, saved queries and folders, favourites, table folders and history. Settings arrive through `HostSettings` during the pass, and Team Library reads the engine on every status signal. A view never reads the core after a pass itself.
- **One service holds the state file.** `SyncEngineHost` lets the open service go before another provider's opens, and closes it once its marks are flushed (`SyncService.close`, core ADR 0086): no pass of it runs after, and its state files go once no caller holds it. A caller keeps one service for a whole operation and never asks the host for another while it holds one: the new service waits for the file the held one keeps.
- **The downgrade mirror owns the Swift engine's metadata.** While the previous stable runs the Swift engine, `LegacySyncMetadataMirror` writes what that build reads after every committed pass, the change token last, and marks the ids of each journal write, both as the engine hands them over (0054, Downgrade mirror). A quit waits, bounded, for the marks of every write told so far (`SyncProviderCoordinator.flushBeforeQuit`). Nothing else writes the token, the dirty and tombstone keys, standing, the held and deferred sets or `SyncRecordCache`, or the engine reads that as the previous stable having run and imports them again. The format stays the one `SyncMetadataStorage` and `SyncRecordCache` read in that build.

## Which store owns what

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
