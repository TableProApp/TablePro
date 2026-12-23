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

Each workflow's `on:`, job `if:`, steps and comments are the record of what it runs and why. Read the workflow before changing it.

## Required checks

- main requires `CI`, the last job of `ci.yml`. There is no merge queue and strict is off: a pull request squash-merges on its own green run, and the main push tests what changed again. Admins can bypass in pull_request mode.
- `release/*` requires `CI` and `PR title` (ruleset 25435242). `release/0.82` was cut before `ci.yml`: it keeps its own workflow files and the old per-workflow checks (ruleset 23957966).
- `PR title` (`pr-title.yml`) is advisory on main: the reviewer reads the squash subject. It also runs the changelog check, since a title edit starts no CI run.
- `CI` fails when a job it needs failed or was cancelled, or when the plan selected a job that did not succeed. A job the plan left out is skipped, which passes.
- Tags never move (ruleset 25308039, no bypass). Only admins create `release/*` and the `v*`, `ios-v*`, `linux-v*`, `windows-v*`, `libs-*` and `plugin-*` tags.

## Reading a red check

- Open the CI run and read the red job under it. `CI` only lists the results.
- PR CI tests the merge with main as of the trigger, and a re-run reuses that merge. After main is fixed, merge main in instead of re-running.
- Artifacts, annotations and summaries: `.claude/skills/fix-issue/references/verification-apple.md`, Reading CI.

## What runs where

- `ci.yml` runs on every PR, pushes to main and `release/**`, and by dispatch. `Plan` runs the detector per suite, then calls each workflow whose suite is true: `ci-lint.yml` (always), `macos-tests.yml`, `ios-tests.yml`, `build-linux.yml`, `linux-packages.yml`, `linux-zig-packages.yml`, `core.yml` and `windows.yml`.
- A `release/**` push, or a PR into one, runs no Linux, core or Windows job: Linux ships from main or `linux-X.Y`, and the core and the Windows app have no release line.
- The base is a PR's base SHA, or on a push the head SHA of the last green CI push run on the same branch. No such run, or a dispatch, runs everything. A dispatch never counts as a branch's last green run or for a tag.
- A release PR changes only the changelog, which no suite reads, so its merge runs Lint only. `version.py check` then takes each test job from the line's last run that passed it (`apple/RELEASING.md`, Branches).
- `ci.yml` calls `linux-packages.yml` with `quick`: one `.deb` and one `.rpm`, without their test suites. The nightly and a release build and test every series and release.
- `nightly.yml` is the one schedule: every suite in full on main, the coverage pull requests leave out, and the Release Build job, which builds and packages the app and every registry plugin as a tag does, unsigned. No tag waits for it. It also publishes the AI model catalog (`ai-models.yml`), as a push to main that changes `core/crates/ai/ai-models.json` does.
- macOS Tests runs the Unit and UI plans in full, with no shard, parallel, iteration or retry flag.
- macOS Tests and iOS and Package Tests build the core with `build-core.sh --no-lto`, since its fat LTO link took 19 to 25 minutes of each run. `core.yml`, Release and the Release Build job build it with the LTO it ships with.
- A `v*` tag runs only `release.yml`, a `linux-v*` tag only `release-linux.yml`, a `windows-v*` tag only `release-windows.yml`. The last two also run by dispatch: `release-windows.yml` then publishes nothing (`windows/RELEASING.md`), and `release-linux.yml` publishes nothing with `dry-run` and otherwise uploads a packaging fix (`linux/docs/releasing.md`).
- By dispatch only: `windows-grid-gate.yml`, whose timings vary too much between hosted runners to gate a merge (`windows/docs/decisions/0003-data-grid-control.md`, Gate), and `windows-debug-app.yml` (`windows/AGENTS.md`, Commands).

## Change detector

- `scripts/ci/detect-changed-paths.sh [--base <sha>] [--head <rev>] <suite>` prints `true` or `false`, and holds each suite's paths. No base prints true; an all-zero base diffs from the merge base with `origin/main`.
- Three names say less than they do: `linux-deps` adds the minimum Rust version, the aarch64 Flatpak and the advisory database, `release` is what the Release Build job reads, and `shipped` is `release` without `.github/`, which `version.py check` reads.
- Every suite but `shipped` watches `ci.yml` and its own workflow. A path a suite newly reads joins its pattern in the same change.

## Runners

- Xcode jobs run on `xcode-27`, GitHub's standard Xcode 27 image, free for a public repository. `macos-latest` carries no Xcode 27. `setup-xcode` pins the Xcode build.
- Every job runs on a GitHub-hosted runner of the Free plan: at most 5 macOS jobs and 20 jobs in all at once. There is no self-hosted or larger runner.

## Caches

- Every cache shares the repository's 10 GB, and the least recently used goes first. A Cargo cache is saved from main only, since a pull request's cache serves that pull request alone and evicts main's, and its build keeps line tables only (`CARGO_PROFILE_DEV_DEBUG`).
- Only a cache that saves several minutes per GB earns its place. In December 2026 the jobs asked for about 20 GB, so more than half their runs found none, and Core on Windows Arm64 took 66 minutes instead of 13.
  - The Docker driver, session and SQL Server login jobs, the core and bindings jobs on macOS and the Swift package checkouts keep none: those measured saved 1 to 14 minutes for 0.4 to 2.1 GB each.
  - Xcode's compilation cache stays off. A one-line app change recompiles the app and its tests, so a full cache saved 15% of a build, for 1.35 GB.
- `setup-ghostty-vt` caches the built libghostty-vt per target and saves it on every ref. A job that builds the terminal uses it, directly or through `prepare-build`.
- `release-windows.yml` restores no cache. There is no libs or DerivedData cache: the libs download takes about 16 seconds.

## Writing workflow and lint code

- Pin every action by commit SHA. Check out with `persist-credentials: false` unless the job pushes with git; a gh-pages writer says so with `# zizmor: ignore[artipacked]`.
- Pull a Docker Hub image through `mirror.gcr.io`, which needs no login: AWS-hosted runners go over Docker Hub's anonymous pull limit.
  - Test fixtures: `TABLEPRO_TEST_DOCKER_HUB_MIRROR`, which falls back to Docker Hub like a daemon's `registry-mirrors` (`core/docs/testing.md`, Docker or Podman). A daemon setting cannot help a job container, whose tests reach a daemon no step of the job configures.
  - Job images, `docker run` and a script's image variable (`UBUNTU_IMAGE` for `build-deb.sh`): `mirror.gcr.io/library/<image>`, official images only. The runner pulls a job image with no fallback, and the mirror keeps the most pulled images cached.
- The Lint job (`ci-lint.yml`) runs actionlint, pinned by checksum, `shellcheck --severity=warning` over every tracked `*.sh`, and zizmor offline at medium over all of `.github`, then the release tooling's tests and the repo invariants.
- Blocking: compiler, test, format, license, correctness and changelog checks. Advisory: the PR title and prose style.
- `apple/scripts/ci/summarize-xcresult.sh` writes the step summary and fails a bundle or `swift test` run that executed no test.
- Nested `.swiftlint.yml` files under `apple/TableProTests`, `apple/Plugins` (not `TableProPluginKit`), `apple/TableProMobile` and `apple/TableProUITests` use `only_rules`, so a new rule applies there only once listed.
