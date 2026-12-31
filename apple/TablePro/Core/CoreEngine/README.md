# CoreEngine

Shared scaffolding for a database engine that runs on the Rust core through `TableProFFI`'s `EngineSession`. An engine
subclasses `CoreEngineDriver` and fills a few hooks; session handling, cancellation, error wrapping and transactions stay
in the base. Oracle (`../OracleEngine`) is the first engine on it.

No SQL lives on this side. The core writes every statement; the adapter maps settings, values and errors. See
`core/docs/decisions/0154-the-apple-apps-run-oracle-on-the-core.md`.

## What the base owns

`CoreEngineDriver` holds `config` and a `CoreEngineState` box (`session`, `server`, `holdsTransaction`, `stops`). It
implements `connect`, `disconnect`, `ping`, `applyQueryTimeout`, `hasLostConnection`, `serverVersion`, `serverIdentity`,
`beginTransaction`/`commitTransaction`/`rollbackTransaction`, `sessionTransactionState`, `cancelQuery`, and the call
wrappers `call`/`callSession`/`stoppable`. `CoreEngineCall` carries task cancellation into the core and maps the error.
`CoreEngineForwarder` opens the second path through the connection's tunnel for a listener redirect.

An engine keeps its own locked state for engine-specific fields (Oracle's schema, server output, held rows, roles,
containers). Reach the base state through `engine`, `openEngine()`, `holdsTransaction`, `connectedServer` and
`noteTransactionState(_:previous:)`.

## Hooks a new engine implements

Required (the base calls them; a subclass that skips one traps):

- `connectOptions() -> EngineOptions`: map the connection config to core options.
- `serverProductName: String`: the product shown in the server identity.
- `loginErrorMap(options:)`: map a core error from the login handshake. Built from the options.
- `statementErrorMap()`: map a core error from a running statement. Built eagerly, so it captures the transaction state
  at call start.

Optional (safe defaults):

- `establishLogin(on:)`: runs after login, before the session is installed. Store post-login state here (Oracle reads
  the login schema and resets its own state). Default: nothing.
- `clearEngineState()`: reset the engine's own state on disconnect. Default: nothing.
- `prepareListedCall()`: a guard `call` runs before a statement that reads listed objects (Oracle's container check).
  Default: nothing.
- `mapSettleError(_:)`: last remap for a commit or rollback error (Oracle turns a timeout into "unconfirmed"). Default:
  unchanged.
- `notConnectedError()`: the error thrown with no session. Default: `CoreEngineError.notConnected`.

The engine still declares its own `capabilities`, `supportsSchemas` and `supportsTransactions` for `PluginDatabaseDriver`.

## Converging an engine onto the core

1. Add `TablePro/Core/<Engine>Engine/` with the adapter. Cross-platform code goes in its `Shared/` subfolder; Mac-only
   UI (routine debugger, connection diagnostics) stays at the folder root. Make the driver
   `final class <Engine>EngineDriver: CoreEngineDriver, PluginDatabaseDriver` and fill the hooks above.
2. Add a compiled plugin `<Engine>EnginePlugin` (see `OracleEnginePlugin`) and register it in
   `TablePro/Core/Plugins/PluginManager+CompiledDrivers.swift`: a `CompiledDriver(id:plugin:)` in `CompiledDriver.all`,
   keyed by the id the downloadable plugin had so a copy already on the Mac is found and the registry never offers one.
3. Delete the old `apple/Plugins/<Engine>DriverPlugin` in the same PR. The engine now ships in the app, not as a bundle.
   Drop its target from `apple/project.yml` and `.github/plugin-registry.json`, and its hand-written SQL.
4. The iOS target lists sources by directory, so add `- ../TablePro/Core/<Engine>Engine/Shared` to
   `apple/TableProMobile/project.yml` next to the CoreEngine and OracleEngine entries. The Mac target picks the folder up
   through its recursive `TablePro` path.
5. Run `apple/scripts/generate-project.sh` after any file is added, moved or deleted.
6. Fix the ratchets the deletion moves (source counts, plugin-provides, registry parity), update the docs page, and
   verify with `.claude/skills/fix-issue/scripts/verify.sh`.
