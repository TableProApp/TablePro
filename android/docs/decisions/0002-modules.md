# 0002: Four modules, and the core as the data layer

- **Status**: Accepted
- **Date**: 2026-12-28

## Context

Google's guidance splits an app into a UI layer and a data layer, with repositories between them. Here the core already keeps the connections, history, saved queries and results, and it opens and watches the sessions. Google also warns that every module costs build time and configuration, so each needs a reason.

## Decision

| Module | What's in it | May use |
| --- | --- | --- |
| `:app` | Activities, screens, theme, the services Android runs, all words | `:model`, and `:interop` to wire it up |
| `:model` | View models and their state. No Compose UI and no `Context` | `:interop` |
| `:interop` | The only code that holds an object of the core | `:ffi` |
| `:ffi` | The generated bindings, the libraries and JNA. No code written by hand | |

`build-logic` holds the build rules they share.

- **The core is the data layer.** There is no Room, no second store and no use-case layer. DataStore keeps the settings that belong to one device.
- **The core's records, enums and errors go up to the screens as they are.** They are immutable Kotlin values, so a copy of each would only be more to keep in step.
- **SQL, quoting, retries and what counts as destructive stay in the core.** Kotlin reads codes, never the text of a message.

## Consequences

- `:model` and `:interop` are tested on the computer, against the real core.
- An edit in the app never compiles the generated bindings again.
- `:ffi` keeps the compiler's strict settings off, and the other modules keep them on.

## Alternatives considered

- **A module for each feature.** It is Google's pattern for large teams. Every feature here needs the same sessions, grid and editor, so nothing would be isolated and each module would add configuration. Packages are enough.
- **One module.** Then nothing stops a view model from using Compose or an object of the core.
