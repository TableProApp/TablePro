#!/usr/bin/env bash
set -euo pipefail

# Build the SQLite the iOS app links, as Libs/ios/SQLCipher.xcframework.
#
# Usage: ./scripts/ios/build-sqlite-ios.sh
#
# It is the SQLCipher the Mac plugins link, with the same options, except that it cannot load an extension: iOS may
# not run code the app did not ship with (App Store Review 2.5.2).
#
# The app's Swift reads the header from the CSQLite module in Packages/TableProCore, which build-sqlite.sh installs, so
# the framework carries none and this script checks that the two agree.
#
# The app force-loads the archive (TableProMobile/project.yml), so its Swift and the Rust core share this one copy.
# scripts/probes/check-ios-sqlite-link.sh checks the app that came out.
#
# After building, publish it: scripts/publish-libs.sh SQLCipher.xcframework

# shellcheck source=../lib/common.sh
source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/../lib/common.sh"
# shellcheck source=../lib/deployment-target.sh
source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/../lib/deployment-target.sh"
# shellcheck source=../lib/sqlcipher.sh
source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/../lib/sqlcipher.sh"

TARGET="$(ios_deployment_target)"
OUTPUT="$LIBS_DIR/ios/SQLCipher.xcframework"
MODULE_HEADER="$REPO_ROOT/Packages/TableProCore/Sources/CSQLite/include/sqlite3.h"
BUILD_DIR="$(mktemp -d)"
trap 'rm -rf "$BUILD_DIR"' EXIT

echo "🔧 Building SQLCipher $SQLCIPHER_VERSION (SQLite $SQLITE_VERSION) for iOS $TARGET"

generate_amalgamation
if ! cmp -s "$BUILD_DIR/sqlite3.h" "$MODULE_HEADER"; then
    echo "error: ${MODULE_HEADER#"$REPO_ROOT"/} is from another SQLite. Run scripts/build-sqlite.sh first." >&2
    exit 1
fi

build_slice() {
    local sdk_name="$1" triple="$2" slice="$BUILD_DIR/$1"
    mkdir -p "$slice"
    xcrun --sdk "$sdk_name" clang -c "$BUILD_DIR/sqlite3.c" -o "$slice/sqlite3.o" \
        -target "$triple" \
        -O2 \
        -fvisibility=hidden \
        "${SQLITE_OPTIONS[@]}" \
        -DSQLITE_OMIT_LOAD_EXTENSION
    ZERO_AR_DATE=1 xcrun ar rcs "$slice/libsqlcipher.a" "$slice/sqlite3.o"
    echo "✅ $sdk_name ($(du -h "$slice/libsqlcipher.a" | cut -f1))"
}

echo ""
echo "🔨 Compiling..."
build_slice iphoneos "arm64-apple-ios$TARGET" &
device_build=$!
build_slice iphonesimulator "arm64-apple-ios$TARGET-simulator" &
simulator_build=$!
wait "$device_build"
wait "$simulator_build"

verify_deployment_target_for iOS "$TARGET" "$BUILD_DIR/iphoneos/libsqlcipher.a"

mkdir -p "$LIBS_DIR/ios"
rm -rf "$OUTPUT"
run_quiet xcodebuild -create-xcframework \
    -library "$BUILD_DIR/iphoneos/libsqlcipher.a" \
    -library "$BUILD_DIR/iphonesimulator/libsqlcipher.a" \
    -output "$OUTPUT"

echo ""
echo "🎉 ${OUTPUT#"$REPO_ROOT"/} built."
