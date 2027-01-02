#!/usr/bin/env bash
# Builds the shared Rust core as the static libraries the Apple apps link, and its Swift bindings from one of them,
# into Packages/TableProFFI (core/docs/decisions/0010-macos-on-the-core.md). Neither is in git.
#
# The macOS slices link the terminal, on libghostty-vt built with Zig by scripts/ghostty-vt/build-prefix.sh once per
# architecture (core/docs/decisions/0132-the-core-s-terminal-runs-on-libghostty-vt-built-from-source.md). The iOS app has
# no terminal, so its slices leave the feature out and their calls answer terminal.unavailable. Every slice links the
# Oracle engine, the only one the Apple apps run on the core, and the macOS ones its PL/SQL debugger too.
#
# Usage: build-core.sh [--no-lto] [slice...]
#   --no-lto               no LTO and 16 codegen units, for a build only tests run: the shipped fat LTO with one codegen
#                          unit took 19 to 25 minutes of a hosted runner on its own
#   arm64, x86_64, both    the macOS slice for that architecture; both is the universal one the app ships
#   ios                    the iOS slice, for the iPhone and iPad, optimized for size
#   ios-simulator          the iOS Simulator slice, Apple silicon only like the other iOS libraries, optimized for size
# With no slice it builds both. Each run replaces the XCFramework, so name every slice this checkout builds.
set -euo pipefail

APPLE_DIR="$(cd "$(dirname "$0")/.." && pwd)"
REPO_ROOT="$(cd "$APPLE_DIR/.." && pwd)"
PACKAGE_DIR="$APPLE_DIR/Packages/TableProFFI"
BUILD_DIR="$PACKAGE_DIR/Build"
TARGET_DIR="${CARGO_TARGET_DIR:-$REPO_ROOT/target}"
source "$APPLE_DIR/scripts/lib/deployment-target.sh"
source "$APPLE_DIR/scripts/lib/system-sqlite.sh"

usage() {
    echo "Usage: $0 [--no-lto] [arm64|x86_64|both] [ios] [ios-simulator]" >&2
    exit 1
}

PROFILE=()
SLICES=()
for arg in "$@"; do
    case "$arg" in
        --no-lto) PROFILE=(CARGO_PROFILE_RELEASE_LTO=off CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16) ;;
        *) SLICES+=("$arg") ;;
    esac
done
[ ${#SLICES[@]} -gt 0 ] || SLICES=(both)

MACOS_TRIPLES=()
IOS=false
IOS_SIMULATOR=false
for slice in "${SLICES[@]}"; do
    case "$slice" in
        arm64 | x86_64 | both)
            [ ${#MACOS_TRIPLES[@]} -eq 0 ] || usage
            case "$slice" in
                arm64) MACOS_TRIPLES=(aarch64-apple-darwin) ;;
                x86_64) MACOS_TRIPLES=(x86_64-apple-darwin) ;;
                both) MACOS_TRIPLES=(aarch64-apple-darwin x86_64-apple-darwin) ;;
            esac
            ;;
        ios) IOS=true ;;
        ios-simulator) IOS_SIMULATOR=true ;;
        *) usage ;;
    esac
done

# Bash 3.2, which macOS ships, calls an empty array unbound under set -u, hence the ${a[@]+...} forms.
TRIPLES=(${MACOS_TRIPLES[@]+"${MACOS_TRIPLES[@]}"})
[ "$IOS" = false ] || TRIPLES+=(aarch64-apple-ios)
[ "$IOS_SIMULATOR" = false ] || TRIPLES+=(aarch64-apple-ios-sim)
if [ "$IOS" = true ] || [ "$IOS_SIMULATOR" = true ]; then
    IOS_TARGET="$(ios_deployment_target)"
fi

archive() {
    echo "$TARGET_DIR/$1/release/libtablepro_ffi.a"
}

cd "$REPO_ROOT"
# rustup takes the toolchain from rust-toolchain.toml here.
rustup target add "${TRIPLES[@]}"

for triple in "${TRIPLES[@]}"; do
    # rustc and the cc crate read the minimum OS from these, IPHONEOS_ for the device and the Simulator alike.
    # opt-level s takes the core in the iOS app from 40 MB to 27 MB, and the iOS app runs only its library, account and
    # sync. The Mac slice keeps opt-level 3: the Mac app stores query results through the core.
    # scripts/ci/check-shipped-fakes.sh names the same features.
    case "$triple" in
        *-apple-darwin)
            prefix="$("$REPO_ROOT/scripts/ghostty-vt/build-prefix.sh" "$triple")"
            triple_env=(MACOSX_DEPLOYMENT_TARGET="$DEPLOY_TARGET" GHOSTTY_VT_LIB_DIR="$prefix")
            features=(--features "terminal,debugger")
            ;;
        *)
            triple_env=(IPHONEOS_DEPLOYMENT_TARGET="$IOS_TARGET" CARGO_PROFILE_RELEASE_OPT_LEVEL=s)
            features=(--features oracle)
            ;;
    esac
    # The crate is a cdylib for Windows; the Apple apps link a static library, with only the engines they have moved.
    env "${triple_env[@]}" ${PROFILE[@]+"${PROFILE[@]}"} cargo rustc --locked -p tablepro-ffi --lib --release \
        --no-default-features "${features[@]}" --target "$triple" --crate-type staticlib
done

# A slice without the terminal answers terminal.unavailable to every call, which no build of the app would notice.
terminal_symbols() {
    nm -gU "$1" 2>/dev/null | grep -c ' _ghostty_terminal_new$' || true
}

rm -rf "$BUILD_DIR"
mkdir -p "$BUILD_DIR/include" "$PACKAGE_DIR/Sources/TableProFFI"
LIBRARIES=()

if [ ${#MACOS_TRIPLES[@]} -gt 0 ]; then
    mkdir -p "$BUILD_DIR/macos"
    ARCHIVES=()
    for triple in ${MACOS_TRIPLES[@]+"${MACOS_TRIPLES[@]}"}; do
        ARCHIVES+=("$(archive "$triple")")
    done
    for archive in "${ARCHIVES[@]}"; do
        [ "$(terminal_symbols "$archive")" -gt 0 ] \
            || { echo "build-core.sh: $archive does not link libghostty-vt" >&2; exit 1; }
    done
    lipo -create "${ARCHIVES[@]}" -output "$BUILD_DIR/macos/libtablepro_ffi.a"
    lipo -info "$BUILD_DIR/macos/libtablepro_ffi.a"
    verify_deployment_target "$BUILD_DIR/macos/libtablepro_ffi.a"
    verify_system_sqlite "$BUILD_DIR/macos/libtablepro_ffi.a"
    LIBRARIES+=("$BUILD_DIR/macos/libtablepro_ffi.a")
fi

# The Simulator and the device read the same header, so one SDK's marks check both.
ios_slice() {
    mkdir -p "$BUILD_DIR/$1"
    [ "$(terminal_symbols "$(archive "$2")")" -eq 0 ] \
        || { echo "build-core.sh: the $1 slice links libghostty-vt, which the iOS app never runs" >&2; exit 1; }
    cp "$(archive "$2")" "$BUILD_DIR/$1/libtablepro_ffi.a"
    verify_deployment_target_for iOS "$IOS_TARGET" "$BUILD_DIR/$1/libtablepro_ffi.a"
    verify_system_sqlite "$BUILD_DIR/$1/libtablepro_ffi.a" iphoneos ios "$IOS_TARGET" iOS
    LIBRARIES+=("$BUILD_DIR/$1/libtablepro_ffi.a")
}
[ "$IOS" = false ] || ios_slice ios aarch64-apple-ios
[ "$IOS_SIMULATOR" = false ] || ios_slice ios-simulator aarch64-apple-ios-sim

# Generated from a library just built: UniFFI checks at load that the two carry the same API checksums, and every
# slice exports the same API.
cargo run --locked --quiet -p tablepro-bindgen --bin uniffi-bindgen-swift -- \
    --swift-sources --headers --modulemap --module-name TableProFFIC --modulemap-filename module.modulemap \
    "$(archive "${TRIPLES[0]}")" "$BUILD_DIR/include"
mv "$BUILD_DIR/include/TableProFFI.swift" "$PACKAGE_DIR/Sources/TableProFFI/TableProFFI.swift"

# The window cursor ABI (core/crates/ffi/src/window_abi.rs) is raw extern "C", not UniFFI, so its hand-written header
# joins the generated TableProFFIC module. The header is pinned to the Rust structs by window_abi.rs's layout test.
cp "$PACKAGE_DIR/CHeaders/window_abi.h" "$BUILD_DIR/include/window_abi.h"
awk '{ print } /header "TableProFFIC.h"/ { print "    header \"window_abi.h\"" }' \
    "$BUILD_DIR/include/module.modulemap" > "$BUILD_DIR/include/module.modulemap.tmp"
mv "$BUILD_DIR/include/module.modulemap.tmp" "$BUILD_DIR/include/module.modulemap"
grep -q 'header "window_abi.h"' "$BUILD_DIR/include/module.modulemap" \
    || { echo "build-core.sh: could not add window_abi.h to the TableProFFIC module map" >&2; exit 1; }

# The column-batch sink ABI (core/crates/ffi/src/batch_sink.rs) is raw extern "C" too, so its hand-written header joins
# the same module. Kept in step with the Rust by batch_sink.rs's behavior test.
cp "$PACKAGE_DIR/CHeaders/batch_sink.h" "$BUILD_DIR/include/batch_sink.h"
awk '{ print } /header "TableProFFIC.h"/ { print "    header \"batch_sink.h\"" }' \
    "$BUILD_DIR/include/module.modulemap" > "$BUILD_DIR/include/module.modulemap.tmp"
mv "$BUILD_DIR/include/module.modulemap.tmp" "$BUILD_DIR/include/module.modulemap"
grep -q 'header "batch_sink.h"' "$BUILD_DIR/include/module.modulemap" \
    || { echo "build-core.sh: could not add batch_sink.h to the TableProFFIC module map" >&2; exit 1; }

# The terminal frame ABI (core/crates/ffi/src/terminal_abi.rs) is raw extern "C" too, pinned to the Rust structs by
# terminal_abi.rs's layout test. Every slice exports it; without the terminal feature its functions answer null.
cp "$PACKAGE_DIR/CHeaders/terminal_abi.h" "$BUILD_DIR/include/terminal_abi.h"
awk '{ print } /header "TableProFFIC.h"/ { print "    header \"terminal_abi.h\"" }' \
    "$BUILD_DIR/include/module.modulemap" > "$BUILD_DIR/include/module.modulemap.tmp"
mv "$BUILD_DIR/include/module.modulemap.tmp" "$BUILD_DIR/include/module.modulemap"
grep -q 'header "terminal_abi.h"' "$BUILD_DIR/include/module.modulemap" \
    || { echo "build-core.sh: could not add terminal_abi.h to the TableProFFIC module map" >&2; exit 1; }

XCFRAMEWORK_ARGS=()
for library in "${LIBRARIES[@]}"; do
    XCFRAMEWORK_ARGS+=(-library "$library" -headers "$BUILD_DIR/include")
done
xcodebuild -create-xcframework "${XCFRAMEWORK_ARGS[@]}" -output "$BUILD_DIR/TableProFFIC.xcframework"
echo "Built $BUILD_DIR/TableProFFIC.xcframework: ${SLICES[*]}"
