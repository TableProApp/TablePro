#!/usr/bin/env bash
set -euo pipefail

# Prints "true" when a suite has to run for the changes from <base> to <head>, "false" when it can skip.
# Usage: detect-changed-paths.sh [--base <sha>] [--head <rev>] <suite>
# Suites: macos, macos-ui, plugins, ios, hana, release, shipped, swiftlint, linux, linux-docs, linux-deps,
# packages, zig-packages, core, windows, android.
# No suite reads apple/CHANGELOG.md or apple/changelog.d/, so a release PR runs Lint only.

BASE=""
HEAD_REV="HEAD"
SUITE=""
while [ $# -gt 0 ]; do
    case "$1" in
        --base) BASE="${2:-}"; shift 2 ;;
        --head) HEAD_REV="${2:-}"; shift 2 ;;
        -*) echo "detect-changed-paths.sh: unknown flag $1" >&2; exit 2 ;;
        *) SUITE="$1"; shift ;;
    esac
done

cd "$(git rev-parse --show-toplevel)"

SKIP=""
KEEP=""
# Test-only paths of the core the apps link: the sync fakes, the key vectors with their script and fuzz targets, and
# the records' fixtures.
CORE_TEST_ONLY='core/crates/sync/testing/|core/crates/keys/(vectors|fuzz|scripts)/|core/crates/live-text/fuzz/|core/crates/records/fixtures/'
# Each cargo-fuzz project is its own workspace, which no distribution build reads.
FUZZ='core/crates/(keys|live-text)/fuzz/'
case "$SUITE" in
    macos|macos-ui)
        PATTERNS=('apple/TablePro/' 'apple/TableProDockTile/' 'apple/TableProTests/' 'apple/TableProUITests/' 'apple/TestPlans/'
            'apple/Plugins/' 'apple/Packages/' 'apple/Native/' 'apple/Configs/' 'apple/Libs/' 'apple/project\.yml$'
            'apple/TablePro\.xcodeproj/project\.xcworkspace/xcshareddata/swiftpm/Package\.resolved$'
            'apple/scripts/(generate-project|download-libs|create-openssl-dylibs|build-dameng|build-hana)\.sh$'
            'apple/scripts/lib/' 'apple/scripts/ci/(summarize-xcresult|verify-plugin-loads)\.sh$'
            'apple/scripts/localization\.py$' 'scripts/ci/detect-changed-paths\.sh$'
            'apple/scripts/check-pluginkit-abi\.sh$' 'apple/scripts/release/notes\.py$'
            '\.github/actions/(setup-xcode(gen)?|prepare-build)/' '\.github/workflows/(ci|macos-tests)\.yml$'
            # The app links the core's FFI crate without the engines (apple/scripts/build-core.sh), and its macOS slices
            # link the terminal on libghostty-vt.
            'core/' 'Cargo\.(toml|lock)$' 'rust-toolchain\.toml$' 'apple/scripts/build-core\.sh$'
            '\.github/actions/setup-ghostty-vt/' 'scripts/ghostty-vt/(fetch|build-prefix)\.sh$')
        # No driver, test or doc of the core is in the app's library. The app's tests run the script corpus, the
        # model merge cases, the source list cases and the MySQL Workbench files the core's tests run.
        SKIP="core/crates/drivers/|core/crates/[^/]+/tests/|core/.*\\.md\$|$CORE_TEST_ONLY"
        KEEP='core/crates/core/tests/fixtures/sql_script_corpus\.json$|core/crates/ai/tests/model-merge-cases\.json$|core/crates/foreign-import/tests/fixtures/(source_list\.json|mysql_workbench/[^/]+)$'
        # A pull request that changes the core alone still builds the app and runs its Unit plan. The UI plan waits for
        # the push to main.
        if [ "$SUITE" = macos-ui ]; then
            SKIP='core/|Cargo\.(toml|lock)$|rust-toolchain\.toml$'
            KEEP=''
        fi ;;
    plugins)
        # Registry plugins link the TableProCore products.
        PATTERNS=('apple/Plugins/' 'apple/Packages/TableProCore/' 'apple/Native/'
            'apple/Libs/' 'apple/Configs/' 'apple/project\.yml$'
            'apple/TablePro\.xcodeproj/project\.xcworkspace/xcshareddata/swiftpm/Package\.resolved$'
            'apple/scripts/(generate-project|download-libs|create-openssl-dylibs|build-dameng|build-hana)\.sh$'
            'apple/scripts/lib/' 'apple/scripts/ci/verify-plugin-loads\.sh$' 'apple/scripts/check-pluginkit-abi\.sh$'
            '\.github/actions/(setup-xcode(gen)?|prepare-build)/' '\.github/workflows/(ci|macos-tests)\.yml$'
            # prepare-build builds the core, and its macOS slice links the terminal.
            '\.github/actions/setup-ghostty-vt/' 'scripts/ghostty-vt/(fetch|build-prefix)\.sh$'
            # The Unit plan compares every built plugin with the app's curated entries.
            'apple/TablePro/Core/Plugins/PluginMetadataRegistry[^/]*\.swift$'
            'apple/TableProTests/Core/Plugins/PluginMetadataCuratedParityTests\.swift$') ;;
    ios)
        # The package's TableProPluginKit target is a symlink, so git reports its changes here.
        PATTERNS=('apple/TableProMobile/' 'apple/Libs/' 'apple/Plugins/TableProPluginKit/'
            'apple/scripts/(generate-project|download-libs|create-openssl-dylibs)\.sh$' 'apple/scripts/lib/'
            'apple/scripts/ci/(summarize-xcresult\.sh|boot-ios-simulator\.py)$' 'apple/scripts/localization\.py$'
            'scripts/ci/detect-changed-paths\.sh$'
            '\.github/actions/setup-xcode(gen)?/' '\.github/workflows/(ci|ios-tests)\.yml$'
            # The TableProCore package tests read the function names, the outside-reach names and the script corpus
            # the Linux app shares.
            'core/crates/core/tests/fixtures/(state_changing_functions|outside_reach|sql_script_corpus)\.json$'
            # The app bundles the sample database the core holds; the spec scan below reads only apple/ paths.
            'core/resources/Chinook\.sqlite$'
            # The app links the core's FFI crate without the engines, as the Mac app does.
            'core/' 'Cargo\.(toml|lock)$' 'rust-toolchain\.toml$' 'apple/scripts/build-core\.sh$')
        SKIP="core/crates/drivers/|core/crates/[^/]+/tests/|core/.*\\.md\$|$CORE_TEST_ONLY"
        KEEP='core/crates/core/tests/fixtures/(state_changing_functions|outside_reach|sql_script_corpus)\.json$'
        # The iOS project compiles files from Plugins/, Packages/ and TablePro/, so every path its
        # spec reaches outside TableProMobile/ is read from the spec instead of copied here.
        SHARED="$(grep -oE '\.\./(Configs|Packages|Plugins|TablePro)/[^"[:space:]]*' apple/TableProMobile/project.yml \
            | sed -E -e 's#^\.\./#apple/#' -e 's#/\.?$#/#' -e 's#\.#\\.#g' | sort -u)"
        while IFS= read -r shared; do
            PATTERNS+=("$shared")
        done <<< "$SHARED" ;;
    hana)
        PATTERNS=('apple/Native/HanaBridge/' '\.github/workflows/(ci|ci-lint)\.yml$') ;;
    release|shipped)
        # A Release build compiles no test target, so the test folders under Plugins/ and
        # Packages/ are skipped too.
        PATTERNS=('apple/TablePro/' 'apple/TableProDockTile/' 'apple/Plugins/' 'apple/Packages/' 'apple/Native/' 'apple/Configs/' 'apple/Libs/'
            'apple/project\.yml$'
            'apple/TablePro\.xcodeproj/project\.xcworkspace/xcshareddata/swiftpm/Package\.resolved$'
            '\.github/plugin-registry\.json$'
            'apple/scripts/(generate-project|download-libs|create-openssl-dylibs|build-dameng|build-hana)\.sh$'
            'apple/scripts/lib/' 'apple/scripts/release/(build|package|dmg)\.sh$'
            'apple/scripts/release/dmg\.DS_Store$' 'apple/scripts/release/(notes|registry|version)\.py$'
            'apple/scripts/ci/verify-plugin-loads\.sh$' 'scripts/ci/detect-changed-paths\.sh$'
            '\.github/actions/(setup-xcode(gen)?|prepare-build|setup-ghostty-vt)/' '\.github/workflows/(ci|nightly)\.yml$'
            'core/' 'Cargo\.(toml|lock)$' 'rust-toolchain\.toml$' 'apple/scripts/build-core\.sh$'
            'scripts/ghostty-vt/(fetch|build-prefix)\.sh$')
        SKIP="apple/Plugins/[^/]+Tests/|apple/Packages/[^/]+/Tests/|core/crates/drivers/|core/crates/[^/]+/tests/|core/.*\\.md\$|$CORE_TEST_ONLY"
        # shipped is what an X.Y.0 may not change after its newest beta: the release build minus its CI.
        if [ "$SUITE" = shipped ]; then
            KEPT=()
            for pattern in "${PATTERNS[@]}"; do
                case "$pattern" in
                    '\.github/workflows/'* | '\.github/actions/'*) ;;
                    *) KEPT+=("$pattern") ;;
                esac
            done
            PATTERNS=("${KEPT[@]}")
        fi ;;
    swiftlint)
        PATTERNS=('.*\.swift$' '(.*/)?\.swiftlint\.yml$' 'scripts/ci/detect-changed-paths\.sh$'
            '\.github/workflows/(ci|ci-lint)\.yml$') ;;
    linux|linux-docs)
        # The Linux app builds the shared core in the Cargo workspace whose files are at the top.
        PATTERNS=('linux/' 'core/' 'Cargo\.(toml|lock)$' '(rust-toolchain|rustfmt|clippy|deny)\.toml$'
            '\.config/nextest\.toml$' 'scripts/ci/detect-changed-paths\.sh$'
            '\.github/workflows/(ci|build-linux)\.yml$'
            # The library ghostty-vt-sys links, built once per job.
            '\.github/actions/setup-ghostty-vt/' 'scripts/ghostty-vt/(fetch|build-prefix)\.sh$')
        # linux-docs decides the docs links job, which reads every path. The other Linux jobs skip
        # Markdown, except the files a Meson test reads and the notices the build installs.
        if [ "$SUITE" = linux ]; then
            SKIP='(linux|core)/.*\.md$'
            KEEP='linux/CHANGELOG\.md$|linux/docs/regression-tests\.md$|linux/data/'
        fi ;;
    linux-deps)
        # The Linux checks a dependency, toolchain or manifest change needs beyond the baseline: the minimum Rust
        # version with the distribution's compiler, the Arm64 Flatpak and the advisory database.
        PATTERNS=('Cargo\.(toml|lock)$' '(linux|core)/(.*/)?Cargo\.toml$' '(rust-toolchain|deny)\.toml$'
            'linux/build-aux/flatpak/' 'linux/build-aux/debian/control$'
            'linux/build-aux/packaging/add-(rust-toolchain-)?ppa\.sh$' 'scripts/ci/detect-changed-paths\.sh$'
            '\.github/workflows/(ci|build-linux)\.yml$'
            # The Flatpak builds libghostty-vt from the tarballs and Zig the lock pins.
            'core/crates/ghostty-vt-sys/ghostty-vt\.lock$')
        SKIP="$FUZZ" ;;
    packages)
        # The clean distribution builds: what declares a build or runtime dependency, how the build runs and installs,
        # and the packaging itself. A source change alone builds no package.
        PATTERNS=('Cargo\.(toml|lock)$' '(linux|core)/(.*/)?Cargo\.toml$' 'rust-toolchain\.toml$'
            'linux/build-aux/(debian|rpm|packaging|flatpak|about)/' 'linux/build-aux/[^/]+$' 'linux/about\.toml$'
            'linux/meson\.(build|options)$' 'linux/(.*/)?meson\.build$' 'linux/po/LINGUAS$'
            'scripts/ci/detect-changed-paths\.sh$' '\.github/workflows/(ci|linux-packages)\.yml$'
            '\.github/actions/linux-package-disk/' 'core/crates/ghostty-vt-sys/ghostty-vt\.lock$')
        SKIP="linux/.*\\.md\$|$FUZZ" ;;
    zig-packages)
        # The zig0.17 packages and what decides whether and how the .deb and .rpm build the terminal: the packaging
        # folders whole, the app's features and the Meson option, and the manifests and build inputs of the terminal's
        # crates. Anything else, such as their sources, the workspace's manifest and Cargo.lock, waits for Sunday's
        # nightly.
        PATTERNS=('linux/build-aux/(zig|packaging|debian|rpm)/' '\.github/actions/linux-package-disk/'
            'linux/crates/app/(meson\.build|Cargo\.toml)$' 'linux/meson\.options$' 'core/crates/terminal/Cargo\.toml$'
            'core/crates/ghostty-vt-sys/(Cargo\.toml|ghostty-vt\.lock|build\.rs)$'
            'scripts/ci/detect-changed-paths\.sh$' '\.github/workflows/(ci|linux-zig-packages|linux-packages)\.yml$')
        SKIP='linux/.*\.md$' ;;
    core)
        # core.yml: the core on Windows and macOS, and its Swift bindings, which take the deployment target from
        # apple/project.yml. A change to linux/ alone runs none of it.
        PATTERNS=('core/' 'Cargo\.(toml|lock)$' 'rust-toolchain\.toml$'
            'scripts/ci/(detect-changed-paths\.sh|start-windows-sshd\.ps1)$'
            'apple/project\.yml$' 'apple/Packages/TableProFFI/' 'apple/scripts/build-core\.sh$'
            'apple/scripts/lib/(deployment-target|system-sqlite)\.sh$' '\.github/workflows/(ci|core)\.yml$'
            '\.github/actions/setup-ghostty-vt/' 'scripts/ghostty-vt/(fetch\.(sh|ps1)|build-prefix\.sh)$'
            # The notices of the crates the macOS app's core links.
            'apple/scripts/(update-core-licenses\.sh|about/)' 'linux/about\.toml$'
            'linux/build-aux/about/(fallbacks|third-party\.json)\.hbs$' 'linux/build-aux/packaging/crate_notices\.py$'
            'apple/TablePro/Resources/ThirdPartyLicenses/texts/tablepro-core-crates\.txt$')
        SKIP='core/.*\.md$' ;;
    windows)
        # The .NET tests run the whole core through its FFI crate, so any core or workspace change runs them. The core
        # they build links the terminal on libghostty-vt.
        PATTERNS=('windows/' 'core/' 'Cargo\.(toml|lock)$' 'rust-toolchain\.toml$'
            'scripts/ci/(detect-changed-paths\.sh|start-windows-sshd\.ps1)$' '\.github/workflows/(ci|windows)\.yml$'
            '\.github/actions/setup-ghostty-vt/' 'scripts/ghostty-vt/(fetch\.(sh|ps1)|build-prefix\.sh)$')
        SKIP='(windows|core)/.*\.md$' ;;
    android)
        # The app links the core's FFI crate for a phone, and its JVM tests link it for the runner. ktlint takes its
        # rules from .editorconfig.
        PATTERNS=('android/' 'core/' 'Cargo\.(toml|lock)$' 'rust-toolchain\.toml$' '\.editorconfig$'
            'scripts/ci/detect-changed-paths\.sh$' '\.github/workflows/(ci|android)\.yml$'
            '\.github/actions/setup-android/')
        # Neither build links the engines Android leaves out, the terminal or the core's tests.
        SKIP="(android|core)/.*\\.md\$|core/crates/drivers/(cassandra|clickhouse|duckdb|hana|libsql|mssql|oracle)/"
        SKIP="$SKIP|core/crates/(terminal|ghostty-vt-sys|test-fixtures|test-support)/"
        SKIP="$SKIP|core/crates/([^/]+|drivers/[^/]+)/tests/|$CORE_TEST_ONLY" ;;
    *)
        echo "detect-changed-paths.sh: expected macos, macos-ui, plugins, ios, hana, release, shipped, swiftlint, linux, linux-docs, linux-deps, packages, zig-packages, core, windows or android, got '$SUITE'" >&2
        exit 2 ;;
esac

# A new branch has no previous commit, so it is compared with the point where it left main.
if [ -n "$BASE" ] && [ -z "${BASE//0/}" ]; then
    BASE="$(git merge-base "$HEAD_REV" origin/main 2> /dev/null || true)"
fi

if [ -z "$BASE" ]; then
    echo "true"
    exit 0
fi

# Raw NUL-separated paths: core.quotePath would quote a non-ASCII path and defeat the ^ anchor.
# Files rather than $(...), which drops NUL bytes and would hide grep's exit status.
CHANGED="$(mktemp)"
RELEVANT="$(mktemp)"
trap 'rm -f "$CHANGED" "$RELEVANT"' EXIT
git -c core.quotePath=false diff --no-renames --name-only -z "$BASE" "$HEAD_REV" > "$CHANGED"
if [ -n "$SKIP" ]; then
    LC_ALL=C grep -zvE "^($SKIP)" "$CHANGED" > "$RELEVANT" || [ $? -eq 1 ]
    if [ -n "$KEEP" ]; then
        LC_ALL=C grep -zE "^($KEEP)" "$CHANGED" >> "$RELEVANT" || [ $? -eq 1 ]
    fi
else
    cp "$CHANGED" "$RELEVANT"
fi

JOINED="$(IFS='|'; echo "${PATTERNS[*]}")"
status=0
LC_ALL=C grep -zqE "^($JOINED)" "$RELEVANT" || status=$?
case "$status" in
    0) echo "true" ;;
    1) echo "false" ;;
    *) exit "$status" ;;
esac
