#!/usr/bin/env bash
set -euo pipefail

# Checks that a built iOS app runs on one SQLite, the SQLCipher in Libs/ios/SQLCipher.xcframework: its Swift and the
# Rust core both. A call left to the system's library would read an encrypted file as damaged, and two copies in one
# process break each other's locks (core/docs/decisions/0010-macos-on-the-core.md).
#
# Usage: scripts/probes/check-ios-sqlite-link.sh <TableProMobile.app>
#
# Run after changing how the app links SQLite.

APP="${1:?Usage: scripts/probes/check-ios-sqlite-link.sh <TableProMobile.app>}"
failed=0

# A Debug build keeps the app's code in a dylib beside a small executable.
for binary in "$APP/TableProMobile" "$APP/TableProMobile.debug.dylib"; do
    [ -f "$binary" ] || continue
    symbols="$(nm "$binary" 2> /dev/null || true)"
    outside="$(awk '$1 == "U" && $2 ~ /^_sqlite3_/ { print $2 }' <<< "$symbols")"
    if [ -n "$outside" ]; then
        echo "❌ $(basename "$binary") takes these from the system's SQLite:" >&2
        echo "$outside" >&2
        failed=1
    fi
    if grep -q ' _sqlcipher_extra_init$' <<< "$symbols"; then found=1; fi
done

if [ -z "${found:-}" ]; then
    echo "❌ $APP does not hold SQLCipher, or its symbols are stripped" >&2
    failed=1
fi
[ "$failed" -eq 0 ] || exit 1
echo "✅ $(basename "$APP") runs on SQLCipher alone"
