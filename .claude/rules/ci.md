---
paths:
  - ".github/workflows/**/*"
  - ".github/actions/**/*"
  - ".github/actionlint.yaml"
  - ".github/dependabot.yml"
  - "scripts/ci/**/*"
  - "apple/scripts/ci/**/*"
  - "scripts/release/**/*"
  - "apple/scripts/release/**/*"
  - "apple/.swiftlint.yml"
  - "**/.swiftlint.yml"
---

# CI

Each workflow file says what it runs and when. Read it before you change it.

## Merging

- `main` needs the `CI` check, the last job of `ci.yml`. A job the plan left out counts as passed. `release/*` also needs `PR title`.
- A pull request tests the merge with `main` from the time it started, and a re-run uses that same merge. When `main` is what was broken, merge it in again.
- Tags never move. Only admins create release branches and tags.
- To see why a check failed, open the red job under the CI run: `.claude/skills/fix-issue/references/apple.md`, `linux.md`, `windows.md` or `android.md`.

## Choosing what runs

- `scripts/ci/detect-changed-paths.sh <suite>` decides which jobs a change needs. When a job starts reading a new path, add it there.
- On a push, a change is compared with the last push to that branch that passed. A run you start by hand never counts as one.
- Linux, core, Windows and Android jobs don't run for `release/**`.
- A pull request that changes only the core skips the macOS UI plan (`macos-ui`). The push to `main` runs it.
- The Android jobs build each library once and hand it on, so a job that runs Gradle leaves out the tasks that would build it again (`BUILT` in `android.yml`).
- Three suite names say less than they do: `linux-deps` also checks the oldest Rust version and the Arm Flatpak, `release` is what the nightly release build reads, and `shipped` is `release` without `.github/`.

## Writing a workflow

- Pin actions by commit SHA, and check out with `persist-credentials: false` unless the job pushes.
- Save Cargo caches from `main` only. All caches share 10 GB, and a pull request's would push out the ones everybody uses.
- Add a cache only when it saves many minutes for its size. The Docker test jobs, the macOS core jobs, the Android jobs and the Swift packages have none, so that the Windows and Linux core caches stay in.
- Xcode's compilation cache stays off in CI. One changed line in the app recompiles the app and its tests, so it saved 15% of a build for 1.35 GB.
- Pull Docker Hub images through `mirror.gcr.io`, or a runner hits the anonymous limit. Test fixtures use `TABLEPRO_TEST_DOCKER_HUB_MIRROR`.
- Maven Central has such a limit too, so the Android jobs ask Google's copy first: `android/ci/maven-mirror.init.gradle.kts`.
- Xcode jobs use `xcode-27`. We're on GitHub's free runners: 5 macOS jobs and 20 in all at once.
- Use `build-core.sh --no-lto` in test jobs. The full link takes about 20 minutes.
- A new SwiftLint rule reaches the test, plugin and iOS folders only once their own `.swiftlint.yml` lists it.
