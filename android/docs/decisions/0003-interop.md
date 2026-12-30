# 0003: Calling the core from Kotlin

- **Status**: Accepted
- **Date**: 2026-12-28

## Context

The core has one API, written with UniFFI, and a small C API for what a grid reads while it scrolls ([core 0002](../../../core/docs/decisions/0002-uniffi-bindings.md), [core 0003](../../../core/docs/decisions/0003-result-windows-for-native-grids.md)). UniFFI writes Kotlin that calls the library through JNA. It also has a newer generator that uses JNI.

The generated code brings traps. An object passed to the core after it is closed is undefined behavior. A coroutine that is cancelled drops the call without telling the server. A callback that throws an `Error` looks like success to the core. A record with a password prints it in `toString()`.

## Decision

- **UniFFI's Kotlin over JNA.** One generator and one API for every platform.
- **Gradle writes the bindings when it builds**, from the core built for the computer, and nobody commits them.
- **What only Android needs is not in that API.** `CoreLibrary` has JNI functions of its own for the `Context` and the phone's certificate authorities ([core 0156](../../../core/docs/decisions/0156-android-checks-certificates-against-authorities-the-app-hands-over.md)).
- **An object of the core never leaves `:interop`.** The `checkCoreBoundary` task fails when `:model` or `:app` names one, or a record that holds a secret. Other values may pass.
- **One wrapper makes every call.** It turns a cancelled coroutine into the core's `CancelToken` and waits for the real outcome, off the main thread.
- **The grid's rows cross through the C API**, one window per call, copied into Kotlin arrays on a background thread.

## Consequences

- A cancelled save still learns whether it was committed.
- `:interop` closes every object by hand. The garbage collector is only a safety net.
- JVM tests load the same bindings and a core built for the computer, so they need no emulator.
- A reader sees a changed API in the Rust diff, not in Kotlin.
- UniFFI's crash [#2624](https://github.com/mozilla/uniffi-rs/issues/2624) has been seen in other apps, and nobody knows its cause. The thin wrapper lets us change the generator.

## Alternatives considered

- **UniFFI's JNI generator.** It is many times faster per call. It is still marked experimental, and in the version we could use the first callback from one of the core's threads crashes on Android ([#3116](https://github.com/mozilla/uniffi-rs/issues/3116)).
- **A JNI layer of our own for the grid.** It saves a few microseconds on a call that runs a few times a second, and it is one more unsafe crate.
- **Committing the bindings, as Windows does.** A reviewer sees them. The file is 3 MB and would change in nearly every pull request to the core, and the build needs Rust for the library anyway.
- **Copying nothing, as Windows does.** C# can stop a window from outliving the core's memory. Kotlin can't, and Compose may read it after the next one was fetched.
