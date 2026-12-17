# 0043: Settings sync by category

- **Status**: Accepted; supersedes the settings part of [0029](0029-tablepro-sync.md), Switches; the approval of an AI provider and address superseded by core 0114; the settings categories amended by [0054](0054-export-results-offers-csv-options.md)
- **Date**: 2026-11-29

## Context

[0029](0029-tablepro-sync.md) synced no settings, since the core's `windows_settings` registry named no category. [Core 0091](../../../core/docs/decisions/0091-windows-and-linux-settings-sync-by-category.md) names them, by `settings.json`'s option names, with what stays on the device and what waits for approval. The core's engine reads and writes a platform's settings through the host's `HostSettings`, one JSON document per category. The macOS app's `HostSettingsCatalog` and `HostSettingsKept` are the reference.

## Decision

- **Interop.** `ISyncSettings` gives the categories and applies a pull's documents; `TableProCore.OpenSyncAsync` takes it and the core calls it on a thread of its own. `TableProSync.RecordHostChangesAsync` tells the engine which records a local write changed.
- **The host.** `SyncSettingsHost` in `TablePro.App.Model` runs each call on the UI thread, where `AppSettings` lives. `SettingsCatalog` turns the settings into the eight categories of core 0091 and a pulled document back into settings: an option the document leaves out takes the app's default, one of another type keeps what this PC holds. A write is on disk before the call returns; a write that fails fails the pass.
- **Kept values.** What `settings.json` cannot keep as sent, a category or an option a newer build added, or a value `Normalized` reads another way, is kept in `sync-settings-kept.json` with what this PC held right after the pull, and goes back to the engine as sent until an edit here changes it, as the Mac keeps them. Each build offers the kept values to the settings once. An unreadable file fails the pass, and a pull past 1 MiB a document, 512 kept categories or 4 MiB kept fails rather than drop one.
- **Local edits.** After `Workbench.UpdateSettings` writes, the categories whose documents changed go to `RecordHostChangesAsync`. A pull's write tells the engine nothing and raises `SettingsSynced`, on which Settings reads its controls again.
- **The switch.** Settings under What syncs, on by default as on the Mac, leaves `windows_settings` out when off.

## Rationale

- **The Mac's shape.** The categories, the device-only settings and the kept values follow the macOS host, so a rule the engine relies on, as a category never read as deleted, holds here too.
- **The UI thread.** Every other writer of `AppSettings` runs there, so a pull and an edit never interleave.

## Consequences

- An AI provider or a compatible address from another computer waits for approval in Review, as the Mac's AI settings do; the API key stays in this computer's Credential Manager.
- Column layouts and table filters stay on this PC (core 0091, Consequences).
- The UI tests run signed out and check the switch; the host's rules run against fakes in `TablePro.App.Model.Tests`.
