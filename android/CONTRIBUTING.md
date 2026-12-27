# Contributing to TablePro for Android

[`AGENTS.md`](AGENTS.md) says how the app is organized and what every change needs. This page is about building it.

## Setup

You need a Mac or Linux with:

- JDK 21
- Rust through [rustup](https://rustup.rs), which picks the version in `rust-toolchain.toml`
- the Android SDK, with Android Studio or with the [command-line tools](https://developer.android.com/studio#command-line-tools-only)

Then add the targets once:

```bash
rustup target add aarch64-linux-android x86_64-linux-android
```

`ANDROID_HOME` names the SDK, unless a `local.properties` in `android/` does. Gradle downloads the platform and the build tools it needs once you have accepted the licenses. Install the NDK yourself, at the version `ndk` has in `gradle/libs.versions.toml`:

```bash
sdkmanager --licenses
sdkmanager --install "ndk;<version>"
```

## Build and test

Run these from `android/`:

```bash
./gradlew :app:assembleDebug
./gradlew testDebugUnitTest
./gradlew ktlintCheck lintDebug checkCoreBoundary
```

The build compiles the core first, for the phone and for your computer. The first time takes several minutes. You can change that:

| Option | What it does |
| --- | --- |
| `-Ptablepro.abis=arm64-v8a` | Builds the core for one kind of phone, `arm64-v8a` or `x86_64`. Without it, both |
| `CARGO_PROFILE_DEV_DEBUG=0` | Leaves out debug information, for a smaller and faster build |

`./gradlew ktlintFormat` fixes the style. `./gradlew :app:assembleRelease` makes the minified build that users get, without a signature.

The bindings are written on every build and not committed. After you change what `core/crates/ffi` exports, build again.

## Run the app

Start an emulator or connect a phone, then:

```bash
./gradlew :app:installDebug
```

An emulator reaches your computer at `10.0.2.2`. On Android 17 that needs the local network permission, which you can grant yourself:

```bash
adb shell pm grant app.tablepro.debug android.permission.ACCESS_LOCAL_NETWORK
```

Tests that need a phone are in `src/androidTest/`:

```bash
./gradlew connectedDebugAndroidTest
```

Use an image with 16 KB pages, `google_apis_ps16k`, when you change how the core is built or loaded.
