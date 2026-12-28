# Decisions for the Android app

Each page here records one decision about the Android app and why it was made. A decision for every app goes in [`core/docs/decisions/`](../../../core/docs/decisions/README.md). [The Linux README](../../../linux/docs/decisions/README.md) says how to write one.

## List

The Status line of each page says what later decisions changed.

| # | Decision |
|---|---|
| [0001](0001-toolchain.md) | Toolchain and Android versions |
| [0002](0002-modules.md) | Four modules, and the core as the data layer |
| [0003](0003-interop.md) | Calling the core from Kotlin |
| [0004](0004-sessions-and-process-lifetime.md) | Sessions belong to the process |
| [0005](0005-local-network.md) | Asking for the local network |
| [0006](0006-secrets.md) | Passwords in one file sealed by a Keystore key |
| [0007](0007-picked-files.md) | Picked files are copied into the app |
| [0008](0008-data-grid.md) | A data grid of our own |
| [0009](0009-sql-editor.md) | The SQL editor is a Compose text field |
