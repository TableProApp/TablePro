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

The stores sync touches are in `apple/docs/storage.md`, and `.claude/rules/storage.md` applies here too. The design is core ADR 0054.

- **A new CloudKit type or field reaches Production before any build writes it.** CloudKit rejects the whole record otherwise, and nothing is created for you there.
  1. Add it in Development and deploy it to Production in the CloudKit Console.
  2. Run `apple/scripts/export-cloudkit-schema.sh`. Commit `apple/CloudKit/production-schema.ckdb` and the core's copy the script writes. Don't edit either by hand.
  3. Add it to the matching `verifiedInProduction`, and mark it deployed in `core/crates/records/src/cloudkit/registry.rs`.
- **Write fields through `record.fields(SomeSyncField.self)`**, never `record["..."]`.
- **The core engine decides what syncs.** `SyncProviderCoordinator` only starts passes, and `CloudKitCoreTransport` only maps CloudKit. Merges, retries and deletions belong in the core.
- **Tell the journal after the write lands.** A store calls `SyncHostJournal.recorded` with the ids it saved and removed. It never marks a record dirty or deleted itself.
- **Pulled records reach the app through `SyncPassFollower`.** A view doesn't read the core after a pass.
- **Keep one sync service for a whole operation.** If you ask `SyncEngineHost` for a second one while you hold the first, it waits for the state file the first one has open.
- **Only `LegacySyncMetadataMirror` writes the old engine's metadata**: the change token, the dirty and deleted keys and `SyncRecordCache`. Any other writer makes the engine import everything again.
