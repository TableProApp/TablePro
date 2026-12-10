# 0103: The sync host moves out of ffi into its own crate

- **Status**: Accepted
- **Date**: 2026-12-01

## Context

[0054](0054-one-sync-engine-in-the-core-for-tablepro-sync-and-icloud.md) put one sync engine in `tablepro-sync` for every app. What turns its parts into one app's running sync lived in `core/crates/ffi/src/sync`, the UniFFI library the Swift and C# apps load: the engines over the host's stores, which call reaches which engine, the restarts of a failed start, the moves between providers and their settle as sync opens, the policy watch, the close, the device's secrets, Team Library's owner check and publish, and the names the key flows' answers carry. About a quarter of that folder was this work; the rest was UniFFI records, their conversions and the bridges for the apps' callbacks.

The Linux app links the core crates directly and never `ffi` (`ARCHITECTURE.md`, Dependency graph). To sync it would have to depend on `ffi` as a Rust library, building a second `Core` beside its own storage and secret store and calling UniFFI-shaped APIs inside one process, or write its own copy of the orchestration, which every sync fix would then need twice.

## Decision

- **A crate of its own.** `core/crates/sync-host`, package `tablepro-sync-host`, holds the orchestration. It depends on `account`, `core`, `keys`, `records`, `session`, `ssh`, `storage` and `sync`. `ffi` depends on it, and so will the Linux app.
- **Not a module of `tablepro-sync`.** The orchestration runs on `tablepro_session::runtime::Tasks`, refuses a team copy's tunnel through `tablepro_ssh::SshDestination`, and asks the `DriverRegistry` whether an engine opens a file. `tablepro-sync` needs none of them, and `session` would bring `net` and `ssh` into every crate that takes the engine.
- **What moves.** The engines and their slot, with its close (`engines`), the names of teams, members and key devices (`names`), the open sequence over a plain `OpenParts` in place of `ffi::Core`, with the settle of the moves sync opens with (`open`), `SyncHost` with the routing to each engine, the status and the close (`service`), the moves, the policy watch and `PolicyFenced` (`moves`), `CoreSecrets` over the host's `SecretVault` and a `KeptSecrets` trait for the kinds the app keeps itself (`secrets`), Team Library's owner check, publish, local uses, secret kinds, names and the delete of other owners' data (`team_library`), and the key device naming and credentials to rotate (`keys`). The unit tests of that code move with it.
- **What stays in `ffi`.** Every `#[uniffi::...]` record, enum, object and export, the callback interfaces and their bridges (`HostSettingsBridge`, `HostDeviceStoreBridge`, the `HostSyncedSecrets` bridge to `KeptSecrets`, the CloudKit and legacy mirror bridges), the signal forwarding to `SyncListener` (`events`), the conversions between the core's values and the records (`service_records`, `key_records`, the key flows' record joins), Windows' Credential Manager device store, and the handover of a pulled profile deletion where the Core keeps the profiles' secrets itself ([0111](0111-a-pulled-profile-deletion-reaches-linked-connections-where-the-core-keeps-profile-secrets.md)), which works on that store. Each export reads its arguments, calls `SyncHost` on the runtime, and converts the answer. The generated Swift and C# bindings do not change.
- **The host's values are the core's.** `HostConfig` takes the platform and `tablepro_account::SyncProvider` in place of the UniFFI tags, `OpenParts` takes a `HostAccount`, the `tablepro_account::Account` with the app's own handle on it, in place of `AccountService`, and an `EngineEvents` in place of `SyncListener`, and a call answers `SyncError`, or `HostError` where a blocking task of the host's can fail. A Team Library call names its owner as a `TeamLibraryOwner` in either of the app's spellings, which the core reads after the engine starts, as before.
- **A call does at once what the FFI did before its runtime hop.** Where the FFI read the policy, the library's SSH profiles or the personal engine, stopped iCloud's engine, set its categories or dropped the policy watch before it went to the runtime, the host's method does that work at once and returns a `Call`: the answer when that settled it, else the rest, which the app runs on the runtime. A move's rest goes to the runtime only once sync settled the moves it opened with, which the app waits for where it awaits the call, as the FFI did. The rest holds what the FFI's runtime task held, as the route to the engines or TablePro Sync's slot and engine until the work ends, never the host, so dropping the host stops its iCloud engine whatever call is in flight. Only `open_move`, whose runtime task held the whole service, is an `async` method the app runs on the runtime; the calls that answer at once, as `status`, are plain functions.
- **What the app needs alive lives as long as what used it.** The `HostAccount`'s handle goes wherever the FFI held its `AccountService`: the host, a restart, Team Library's sign-in guard and the CloudKit fence. `OpenParts::kept` holds the FFI's forwarding of the events to `SyncListener` and the profile handover for as long as the host runs, a move it resumes included.
- **iCloud stays behind the same API.** The iCloud engine, `PolicyFenced`, the moves to and from iCloud and the downgrade mirror's marks move with the rest, since `SyncHost` runs them whatever the platform. A host with no `CloudKitTransport` and no legacy mirror, as Windows and Linux, never starts them.

## Consequences

- The Linux app, which opens no sync yet, will open it with `SyncHost::open` over its own stores, passing its `HostDeviceStore`, `HostSettings` and the `SecretVault` `CoreSecrets` takes, and will implement no orchestration.
- A change to how sync runs is made once, in `tablepro-sync-host`; `ffi` changes only when the surface does.
- `ffi`'s tests of its exports stay and run through the host. `tablepro-sync-host`'s `fakes` feature gives them the name tables' constructors.
- The Cargo workspace gains a member, and the lock a package of the workspace only.

## Alternatives considered

- **A module of `tablepro-sync`.** Every crate that takes the engine would take `session`, `net` and `ssh`, and the engine's own tests would build them.
- **Linux depends on `ffi`.** A second `Core` in the process beside the app's own, callback boxes and `String` secrets inside one language, against `ffi` standing in for an app outside Rust.
- **Linux writes its own copy.** Two copies of logic that changes with every sync fix.
