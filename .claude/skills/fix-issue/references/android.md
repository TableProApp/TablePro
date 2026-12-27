# Android

The app is in `android/`, and it calls the core through `core/crates/ffi`. Read `android/AGENTS.md`, and `android/docs/decisions/0003-interop.md` when you touch `:interop`. The oldest system we support is Android 9 (API 28).

Android Lint catches an API that's too new, but not one that behaves differently per version. Check the [behavior changes](https://developer.android.com/about/versions) of each version you rely on.

## Steps

Always pass `--platform android`. The steps run on a Mac or Linux. `android/CONTRIBUTING.md` says what to install.

| Step | When |
| --- | --- |
| `build` | Always |
| `test [module] [filter]` | Always, for `app`, `model` or `interop`. With no module it runs them all, which you want before the pull request |
| `lint` | Always |
| `bindings` | The FFI crate's public API changed, and you want to know if Kotlin still compiles it. There's nothing to commit |
| `core [arm64-v8a\|x86_64]` | The core or how it's linked changed. It also checks the 16 KB pages. The core's own tests run with the steps of your computer's platform |
| `device [module] [filter]` | The change shows, or touches loading the core, the Keystore, a permission or a service. Start an emulator first |

`verify.sh` doesn't make the minified release build. CI does. By hand: `./gradlew :app:assembleRelease` from `android/`.

## Reading a result

- Counts come from the XML reports this run wrote. `INCONCLUSIVE` with no case means the filter matched nothing.
- The first build compiles the core for the phone and for your computer. It takes several minutes and several GB in `target/`.
- An error that names `app.tablepro.ffi` often means the core's API changed under the Kotlin code.
- `UnsatisfiedLinkError` in a JVM test means the core for the computer wasn't found. On an emulator it means the APK lacks its kind of processor.
- A connect to the local network that times out on Android 17, or fails with `transport.local_network_blocked`, lacks a permission. `android/CONTRIBUTING.md` says how to grant it, and `android/docs/decisions/0005-local-network.md` why it exists.
- A crash only in the release build is a missing R8 rule. `android/ffi/consumer-rules.pro` has the ones JNA needs.

## Emulators

- Use the newest image with 16 KB pages, `google_apis_ps16k`, and Android 9 when the change depends on the version.
- Several sessions can share the machine. Start yours on a port of its own, and set `ANDROID_SERIAL` so the step uses only that one:

  ```bash
  emulator -avd <name> -port 5580 -no-window &
  ANDROID_SERIAL=emulator-5580 .claude/skills/fix-issue/scripts/verify.sh --platform android device
  ```

- The computer is `10.0.2.2` from inside the emulator.
- Timings on an emulator say nothing about a phone.
- Stop the ones you started: `adb -s emulator-5580 emu kill`.

## When CI is red

`gh run download <run> -n android-reports`, or `-n android-device-reports-<api>`, has the reports. A pull request tests on one emulator, and the nightly adds the older versions.

"Dependency verification failed" means a library's checksum is missing: `android/CONTRIBUTING.md`, Change a library.

## Research

- Whether an API exists, and since when, is in the [Android reference](https://developer.android.com/reference). For a Jetpack library, read the source at the version in `android/gradle/libs.versions.toml`.
- How it should look and behave is in [Material 3](https://m3.material.io) and the [app quality guidelines](https://developer.android.com/docs/quality-guidelines).
- How the system behaves inside is in [AOSP](https://cs.android.com). Search the [issue tracker](https://issuetracker.google.com) before you write a workaround.

## Screenshots

`adb -s <serial> exec-out screencap -p > after.png`. Switch looks with `adb shell cmd uimode night yes`, and text size with `adb shell settings put system font_scale 2.0`.
