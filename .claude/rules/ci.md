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

## Required checks

- main requires `CI`, the last job of `ci.yml`. There is no merge queue and strict is off: a pull request squash-merges on its own green run, and the main push tests what changed again. Admins can bypass in pull_request mode.
- `release/*` requires `CI` and `PR title` (ruleset 25435242). `release/0.82` was cut before `ci.yml`: it keeps its own workflow files and the old per-workflow checks (ruleset 23957966).
- `PR title` (`pr-title.yml`) is advisory on main: the reviewer reads the squash subject. It also runs the changelog check, since a title edit starts no CI run.
- `CI` fails when a job it needs failed or was cancelled, or when the plan selected a job that did not succeed. A job the plan left out is skipped, which passes.
- Tags never move (ruleset 25308039, no bypass). Only admins create `release/*` and the `v*`, `ios-v*`, `linux-v*`, `windows-v*`, `libs-*` and `plugin-*` tags.

## Reading a red check

- Open the CI run and read the red job under it. `CI` only lists the results.
- PR CI tests the merge with main as of the trigger. After main is fixed, merge main in instead of re-running.
- Artifacts, annotations and summaries: `.claude/skills/fix-issue/references/verification-apple.md`, Reading CI.

## What runs where

- `ci.yml` runs on every PR, pushes to main and `release/**`, and by dispatch. `Plan` runs the detector per suite, then calls each workflow when its suite is true: `ci-lint.yml` (always; SwiftLint with `swiftlint`, the HANA helper with `hana`), `macos-tests.yml` (`macos`, plugins with `plugins`), `ios-tests.yml` (`ios`, TableProOracle with `oracle`), `build-linux.yml` (`linux-docs`, docs job only unless `linux`; `linux-deps` adds the minimum Rust version, the aarch64 Flatpak and the advisory database), `linux-packages.yml` (`packages`, x86_64), `linux-zig-packages.yml` (`zig-packages`, x86_64; it calls `linux-packages.yml` again with the Zig it built, its artifacts named `-zig`), `core.yml` (`core`) and `windows.yml` (`windows`).
- `build-linux.yml` on a change runs the fast job, the default server releases, the x86_64 Flatpak Devel build and its tests, translations and supply chain; no job waits for the fast job. `extended` adds every other server release, the minimum Rust version, the aarch64 Flatpak, paths with spaces and the advisory database. The em dash check warns and never fails.
- A `release/**` push, or a PR into one, runs no Linux, core or Windows job: Linux ships from main or `linux-X.Y`, and the core and the Windows app have no release line.
- The base is a PR's base SHA, or on a push the head SHA of the last green CI push run on the same branch. No such run, as on the first push of a release line, or a dispatch, runs everything. A dispatch never counts as a branch's last green run or for a tag.
- A release PR changes only the changelog, which no suite reads, so its merge runs Lint only. `version.py check` then takes each test job from the line's last run that passed it (`apple/RELEASING.md`, Branches).
- Concurrency in `ci.yml`: a PR keeps its newest run, main pushes run one at a time and a newer pending run replaces the older, and each `release/**` commit and dispatch has its own group. `linux-packages.yml` runs only when called or dispatched, under its caller's concurrency. `ci.yml` calls it with `quick`: one `.deb` and one `.rpm` without their test suites, which `build-linux.yml` runs beside it. The nightly and a release build every series and release and run them.
- `nightly.yml` is the one schedule, at 19:17 UTC: every suite in full on main, with core's Arm64 SSH tunnel tests and `build-linux.yml` extended, then `linux-packages.yml` with the Flatpak repository (arm64 too on Sundays, the second cron line), on Sundays after it `linux-zig-packages.yml`, and the Release Build job, which builds and packages the app and every registry plugin as a tag does, unsigned, on `xcode-27`, in one leg per app arch and one for the plugins, two at a time, and `ai-models.yml`, which regenerates the AI model catalog from models.dev and pushes it to gh-pages as `ai/models-v1.json`. No tag waits for it. GitHub mails a red run to whoever last edited the schedule. A push to main that changes `core/crates/ai/ai-models.json` runs `ai-models.yml` too, which publishes that file as committed.
- macOS Tests runs the Unit and UI plans in full, with no shard, parallel, iteration or retry flag.
- `core.yml` runs the core on Windows x64 and Arm64 and on macOS, where the same job builds the macOS and iOS slices and tests the Swift bindings, and SQL Server's integrated login on Windows x64. iOS and Package Tests builds the Simulator's slice. The SSH tunnel tests through Windows' OpenSSH Server run on x64; Arm64, whose image installs the server in about 20 minutes, runs them nightly.
- macOS Tests and iOS and Package Tests build the core with `build-core.sh --no-lto`: its fat LTO link took 19 to 25 minutes of each run, Rust cache or not. `core.yml`, Release and the Release Build job build it with the LTO it ships with.
- A `v*` tag runs only `release.yml`, a `linux-v*` tag only `release-linux.yml`, a `windows-v*` tag only `release-windows.yml`. The last two also run by dispatch: `release-windows.yml` then publishes nothing (`windows/RELEASING.md`), and `release-linux.yml` publishes nothing with `dry-run` and otherwise uploads a packaging fix (`linux/docs/releasing.md`).
- `windows.yml`'s live job runs the interop tests against MySQL, SQL Server, ClickHouse, Cassandra, MongoDB and Redis on `windows-2025`, beside the x64 job (`windows/docs/decisions/0016-live-server-tests.md`).
- `windows-grid-gate.yml` runs only by dispatch: the Windows data grid's timing and behavior gate on `windows-2025` and `windows-11-arm`, whose numbers vary too much between hosted runners to gate a merge (`windows/docs/decisions/0003-data-grid-control.md`, Gate). `windows.yml` runs the grid's tests on every change.
- `windows-debug-app.yml` runs only by dispatch: the Windows app in Debug as an artifact (`windows/AGENTS.md`, Commands).

## Change detector

- `scripts/ci/detect-changed-paths.sh [--base <sha>] [--head <rev>] <suite>` prints `true` or `false`. No base prints true; an all-zero base diffs from the merge base with `origin/main`.
- Suites: `macos`, `plugins`, `ios`, `oracle`, `hana`, `swiftlint`, `linux` (`linux/`, `core/` and the Cargo workspace files at the top; no Markdown but `linux/CHANGELOG.md`, `linux/docs/regression-tests.md` and `linux/data/`), `linux-docs`, `linux-deps` (Cargo manifests and lock, toolchain, `deny.toml`, the Flatpak manifests, the Debian build dependencies), `packages` (Cargo manifests and lock, toolchain, Meson files, `linux/build-aux/` but its tests, `po/LINGUAS`; no Markdown), `zig-packages` (`linux/build-aux/` `zig/`, `packaging/`, `debian/` and `rpm/` whole, the package disk action, the app's Cargo features and their Meson selection, the Meson options, the terminal crates' manifests, `ghostty-vt.lock` and the sys crate's `build.rs`; no Markdown; the rest, such as the workspace's manifest, waits for Sunday's nightly), `core` (`core/`, `Cargo.toml`, `Cargo.lock`, `rust-toolchain.toml`, the FFI Swift package and what builds it; no Markdown), `windows` (`windows/`, `core/`, `Cargo.toml`, `Cargo.lock` and `rust-toolchain.toml` at the top; no Markdown), `release` (what the Release Build job reads) and `shipped` (`release` without `.github/`; `version.py check` reads it, and `macos` and `ios` for a test job a tag's run left out).
- `macos`, `ios`, `release` and `shipped` also watch the core the apps link: `core/` but its drivers, its crates' `tests/` and its Markdown, the Cargo workspace files and `apple/scripts/build-core.sh`. `macos`, `plugins`, `release` and `shipped` also watch `scripts/ghostty-vt/` and `setup-ghostty-vt`, since the macOS slices link the terminal, and so does `windows`, whose core links it too.
- Every suite but `shipped` watches `ci.yml` and its own workflow. A path a suite newly reads joins its pattern in the same change.

## Runners

- Xcode jobs run on `xcode-27`, GitHub's standard Xcode 27 image, free for a public repository. `macos-latest` carries no Xcode 27. `setup-xcode` pins the Xcode build.
- Every job runs on a GitHub-hosted runner of the Free plan. There is no self-hosted or larger runner. `core.yml` and `windows.yml` use `windows-2025`, `windows-11-arm` and `macos-15`. `release-windows.yml` also installs on `windows-2022`, the oldest Windows a hosted runner has.
- At most 5 hosted macOS jobs and 20 jobs in all run at once.

## Summaries

- `apple/scripts/ci/summarize-xcresult.sh` writes the step summary and fails a bundle or `swift test` run that executed no test.

## Caches

- `~/.spm-cache`, keyed on the app's `Package.resolved`. macOS Tests saves it on a push or nightly miss; Release and the Release Build job only restore it. `~/.spm-cache-ios`, keyed on the iOS project's, is the same for iOS and Package Tests.
- `build-linux.yml`, `core.yml`, `windows.yml` and the `prepare-build` action, which builds the core every macOS project build needs (`core-arch`: arm64 by default, each app leg's arch in Release and the Release Build job; `core-lto: false` in macOS Tests, under a key of its own), cache Cargo through `Swatinem/rust-cache`, saved from main only (pushes and the nightly), since a pull request's cache serves that pull request alone and evicts main's. They build with line tables only (`CARGO_PROFILE_DEV_DEBUG`), about 30% less cache than full debug info, since every cache shares the repository's 10 GB and the least recently used goes first. A Docker suite's cache is the package's, whichever server release the job runs. `windows.yml`'s live job reads the x64 job's cache and `windows-debug-app.yml` the test job's of its architecture; neither saves one. `windows.yml`'s macOS job caches the pinned uniffi-bindgen-cs. `release-windows.yml` restores no cache. No libs or DerivedData cache: the libs download takes about 16 seconds.
- `setup-ghostty-vt` caches the built libghostty-vt per target, keyed on `ghostty-vt.lock`, the sys crate's `build.rs` and `scripts/ghostty-vt/build-prefix.sh`, which builds it, and saves it on every ref: about 11 to 24 MB against a 5 minute Zig build. `core.yml`, `build-linux.yml`'s fast and minimum-Rust jobs, `windows.yml`'s test and live jobs, `windows-debug-app.yml` and `prepare-build` use it. `release-windows.yml` restores no cache, so it runs `fetch.ps1` and the core's build makes the library, about 3.5 minutes per architecture. `prepare-build` runs it per `core-arch`, since `build-core.sh` links the terminal into each macOS slice and none into the iOS ones, which covers macOS Tests, the Release legs, Release plugins and the nightly. `build-linux.yml`'s spaced-paths job builds it from its own checkout, and the Flatpak builds it as a module of its manifests, so `ghostty-vt.lock` also runs the packages and linux-deps checks.

## Writing workflow and lint code

- Pin every action by commit SHA. Check out with `persist-credentials: false` unless the job pushes with git; a gh-pages writer says so with `# zizmor: ignore[artipacked]`.
- Pull a Docker Hub image through `mirror.gcr.io`, which needs no login. AWS-hosted runners go over Docker Hub's anonymous pull limit (runs 44753132425, 45738826351).
  - Test fixtures: `TABLEPRO_TEST_DOCKER_HUB_MIRROR`, which falls back to Docker Hub like a daemon's `registry-mirrors` (`linux/docs/testing.md`, Docker or Podman). A daemon setting cannot help a job container, whose tests reach a daemon no step of the job configures.
  - Job images, `docker run` and a script's image variable (`UBUNTU_IMAGE` for `build-deb.sh`): `mirror.gcr.io/library/<image>`, official images only. The runner pulls a job image with no fallback, and the mirror keeps the most pulled images cached.
- The Lint job (`ci-lint.yml`) runs actionlint, pinned by checksum, `shellcheck --severity=warning` over every tracked `*.sh`, and zizmor offline at medium over all of `.github`, then the release tooling's tests and the repo invariants.
- Blocking: compiler, test, format, license, correctness and changelog checks. Advisory: the PR title and prose style.
- Nested `.swiftlint.yml` files under `apple/TableProTests`, `apple/Plugins` (not `TableProPluginKit`), `apple/TableProMobile` and `apple/TableProUITests` use `only_rules`, so a new rule applies there only once listed.
