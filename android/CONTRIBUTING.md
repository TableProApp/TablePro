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

## Change a library

Versions are in `gradle/libs.versions.toml`. Gradle refuses a file whose checksum isn't in `gradle/verification-metadata.xml`, so add the new ones and commit them with the change:

```bash
./gradlew --write-verification-metadata sha256 ktlintCheck lintDebug testDebugUnitTest assembleDebugAndroidTest
```

This writes what your computer downloads. A new Android Gradle plugin also brings a new `aapt2`, which has a file for each system. Add the other two by hand, from the `.sha256` beside each file on [Google Maven](https://maven.google.com/web/index.html#com.android.tools.build:aapt2).

Dependabot [doesn't write checksums](https://github.com/dependabot/dependabot-core/issues/1996), so its Gradle pull requests stay red until someone adds them to its branch.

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

## Measure on a phone

`:benchmark` scrolls the data grid of a release build, and types in its SQL editor (`EditorTypingBenchmark`). Connect a real phone, charged and cool, since an emulator's timings say nothing:

```bash
./gradlew -Ptablepro.abis=arm64-v8a :benchmark:connectedBenchmarkReleaseAndroidTest \
  -Pandroid.testInstrumentationRunnerArguments.class=app.tablepro.benchmark.GridScrollBenchmark
```

The baseline profile lists the code Android compiles when it installs the app. This writes it to `app/src/release/generated/`, to be committed:

```bash
./gradlew -Ptablepro.abis=arm64-v8a :app:generateReleaseBaselineProfile
```

A run on an emulator only shows that the benchmark still works. It needs `-Pandroid.testInstrumentationRunnerArguments.androidx.benchmark.suppressErrors=EMULATOR`.
