# 0154: The Apple apps run Oracle on the core, through one engine session

- **Status**: Accepted; the first engine of slice 5 of [0010](0010-macos-on-the-core.md), and amends its "No engines in the Apple library" and [0063](0063-the-macos-app-holds-its-results-in-the-core-before-its-engines-move.md)'s host-filled store for this engine
- **Date**: 2026-12-27

## Context

The Mac and iOS apps had an Oracle driver of their own, in Swift, over a fork of a Swift wire library: about 24,000 lines with its tests, a second set of dictionary queries, and defects fixed on one side only. Linux and Windows run on the core's driver. The Swift one did more: Native Network Encryption, 11.2, a PL/SQL debugger, users and roles.

An engine in the Mac app is a `PluginDatabaseDriver`, an ABI third parties build against. The core's sessions are shaped for a frontend that keeps its tabs, saves and schema tree in the core, which the Mac app does not.

## Decision

- **The core's driver gains what the Swift one had**, and the Swift one goes in the same change. There is no release with both.
- **`tablepro-ffi::engine` is a second way into a driver**, for an app that keeps its own tabs and saves. `connect_engine` answers one `EngineSession`, which is one login: an editor session, and a connection for the catalog. It names no engine in its types, so the next one to move uses it as it is.
- **The app holds no SQL for the engine.** Every statement comes from the core: a page of a table, a row's change, a structure change, a grant. Swift maps records and words errors by their codes.
- **Results stay in the core's store.** A run answers a `ResultSet`, and the Mac grid takes it as it is instead of copying it through the plugin path.
- **The adapter is app code**, `apple/TablePro/Core/OracleEngine`, compiled into both apps. The Mac registers it as a built-in driver under the plugin's id, so saved connections open as they did, and it deletes the plugin an older version installed.
- **The Mac library links the engine and the debugger. iOS links the engine alone.** Features of `tablepro-ffi` say which: `oracle` and `debugger`.

## Consequences

- Oracle needs no download on the Mac. Older versions of the app still find the last plugin published for them.
- A Mac that goes back to an older version has to install the plugin again.
- What the server knows is asked, not guessed: the session's schema and what it still holds come from the server, where Swift read them out of the statements it had sent.
- `apple/AGENTS.md` kept engine code out of `TablePro/`. An adapter to the core is the exception, and it goes when the app talks to the core's sessions itself.
- A fix to the driver reaches four apps, and needs a release of each.

## Alternatives considered

- **The plugin stays and wraps the core**: a second copy of the core's static library in the process, with its own runtime, for a driver that has to match the app's build anyway.
- **The Mac app on the core's sessions**: it means moving tabs, saves and the schema tree at once, for every engine.
- **Oracle's own crate straight from Swift**: the wire alone, with the dictionary queries, writes and debugger still in Swift.
