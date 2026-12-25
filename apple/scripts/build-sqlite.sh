#!/usr/bin/env bash
set -euo pipefail

# Build the SQLite static library the SQLite and libSQL plugins link. It is SQLCipher, which is SQLite
# with a page codec, so the SQLite driver can open an encrypted file.
#
# Usage: ./scripts/build-sqlite.sh [arm64|x86_64|both]
#
# Produces Libs/libsqlite3_vendored_{arm64,x86_64,universal}.a and Libs/libsqlite3_vendored.a,
# and installs the matching sqlite3.h into the CSQLite module in Packages/TableProCore.
#
# macOS's own libsqlite3 is compiled with SQLITE_OMIT_LOAD_EXTENSION: sqlite3_load_extension is
# neither declared in the SDK header nor exported from the dylib, so a plugin that links it can
# never load sqlite-vec, SpatiaLite or any other extension. This build keeps extension loading and
# otherwise carries the options the system build offers, so switching the plugins over takes
# nothing away. ENABLE_FTS3_TOKENIZER is left out on purpose: it lets SQL register an arbitrary
# pointer as a tokenizer.
#
# It builds from the source tree, because ENABLE_UPDATE_DELETE_LIMIT changes the generated parser.
#
# SQLCipher refuses to compile unless temporary storage defaults to memory, so nothing it decrypts
# reaches a temporary file. That would also hold a VACUUM of a large unencrypted file in memory, so the
# plugins set temp_store back to FILE on a file they open without a key. The cryptography is
# CommonCrypto's, so whatever links the archive also links Security.framework.
#
# The archive is named libsqlite3_vendored, never libsqlite3: several plugin targets put Libs/ on
# their library search path, and an archive called libsqlite3.a there would win a -lsqlite3 lookup
# over the SDK's dylib.
#
# Symbols are hidden, so neither plugin bundle exports a second sqlite3_open into the process. A
# loadable extension reaches SQLite through the sqlite3_api_routines table it is handed, never by
# symbol, so hiding them costs it nothing.
#
# After building, check it and publish it (never regenerate Libs/checksums.sha256 by hand):
#   scripts/probes/check-sqlite-build.sh
#   scripts/publish-libs.sh libsqlite3_vendored_arm64.a libsqlite3_vendored_x86_64.a \
#       libsqlite3_vendored_universal.a libsqlite3_vendored.a

# shellcheck source=lib/macos.sh
source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/lib/macos.sh"
# shellcheck source=lib/sqlcipher.sh
source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)/lib/sqlcipher.sh"

ARCH="${1:-both}"
LIB_NAME="libsqlite3_vendored"
HEADER_DIR="$REPO_ROOT/Packages/TableProCore/Sources/CSQLite/include"

make_build_dir

echo "🔧 Building SQLCipher $SQLCIPHER_VERSION (SQLite $SQLITE_VERSION)"
echo "   Deployment target: macOS $DEPLOY_TARGET"
echo "   Architecture: $ARCH"
echo "   Build dir: $BUILD_DIR"

build_arch() {
    local arch="$1"
    echo ""
    echo "🔨 Compiling SQLite for $arch..."
    xcrun clang -c "$BUILD_DIR/sqlite3.c" -o "$BUILD_DIR/sqlite3_$arch.o" \
        -arch "$arch" \
        -mmacosx-version-min="$DEPLOY_TARGET" \
        -O2 \
        -fvisibility=hidden \
        "${SQLITE_OPTIONS[@]}"
    rm -f "$LIBS_DIR/${LIB_NAME}_$arch.a"
    ZERO_AR_DATE=1 xcrun ar rcs "$LIBS_DIR/${LIB_NAME}_$arch.a" "$BUILD_DIR/sqlite3_$arch.o"
    echo "✅ ${LIB_NAME}_$arch.a ($(du -h "$LIBS_DIR/${LIB_NAME}_$arch.a" | cut -f1))"
}

# sqlite3ext.h is installed beside sqlite3.h for scripts/probes/check-sqlite-build.sh, which builds a
# test extension against it. The module map names only sqlite3.h, because sqlite3ext.h redefines
# every sqlite3_ function as a macro through the extension API table.
install_headers() {
    mkdir -p "$HEADER_DIR"
    cp "$BUILD_DIR/sqlite3.h" "$BUILD_DIR/sqlite3ext.h" "$HEADER_DIR/"
    echo "📦 Installed sqlite3.h and sqlite3ext.h into ${HEADER_DIR#"$REPO_ROOT"/}"
}

mkdir -p "$LIBS_DIR"
# A worktree links these to another checkout, and a copy onto a link writes there.
rm -f "$LIBS_DIR/$LIB_NAME"{,_universal}.a
generate_amalgamation

case "$ARCH" in
    arm64 | x86_64)
        build_arch "$ARCH"
        cp "$LIBS_DIR/${LIB_NAME}_$ARCH.a" "$LIBS_DIR/$LIB_NAME.a"
        ;;
    both)
        build_arch arm64 &
        arm64_build=$!
        build_arch x86_64 &
        x86_64_build=$!
        wait "$arm64_build"
        wait "$x86_64_build"
        make_universal "$LIB_NAME"
        ;;
    *)
        echo "Usage: $0 [arm64|x86_64|both]"
        exit 1
        ;;
esac

install_headers
verify_deployment_target "$LIBS_DIR"/"$LIB_NAME"*.a

echo ""
echo "🎉 SQLCipher $SQLCIPHER_VERSION built. Next: scripts/probes/check-sqlite-build.sh"
