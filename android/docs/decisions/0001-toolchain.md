# 0001: Toolchain and Android versions

- **Status**: Accepted
- **Date**: 2026-12-28

## Context

The app is Kotlin and Compose over the shared Rust core. Kotlin, the Android Gradle plugin (AGP) and Gradle each support only some versions of the others, and the newest of each are not a supported set. Compose sets the lowest Android SDK the app can compile with, and the version it targets decides which permissions Android asks for.

## Decision

- **Take the newest set that [Kotlin's table](https://kotlinlang.org/docs/gradle-configure-project.html) calls fully supported**, and prove it with a minified release build. The versions are in `gradle/libs.versions.toml` and `gradle/wrapper/`, and Kotlin, AGP and Gradle move in one pull request.
- **JDK 21**, since Robolectric needs it to run the newest Android.
- **Android 9 (API 28) and later, 64-bit only.** The app compiles with SDK 37.1, which Compose asks for, and targets 37.
- **Gradle runs Cargo.** A task of our own in `build-logic` builds the core for arm64-v8a, x86_64 and the computer. The NDK is pinned in the version catalog.
- **A release core has a Cargo profile of its own**, `android`, which optimizes for size.

## Consequences

- One command builds the core, its bindings and the app. A new checkout needs Rust, the SDK and the NDK.
- Google's own table can lag behind Kotlin's. The minified build in CI is what shows whether R8 reads the new Kotlin.
- On Android 17 the app asks for access to the local network from its first version ([0005](0005-local-network.md)).
- NDK 30 links libraries for 16 KB memory pages by default, which Google Play requires. CI checks every library.

## Alternatives considered

- **The newest AGP and Gradle.** They fix deprecation warnings we see today. They are outside the range Kotlin tests, so a failure would be ours to find.
- **Target 36.** Google Play accepts it, and it puts off the local network permission. Everyone who already has saved connections would then meet the question in an update.
- **cargo-ndk.** It sets the compiler variables for us. There are four, and it had no release in over a year when we chose. If the variables grow, the Gradle plugin from Mozilla is the one to look at.
