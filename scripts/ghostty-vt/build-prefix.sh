#!/usr/bin/env bash
#
# Build the libghostty-vt prefix core/crates/ghostty-vt-sys links, for one Rust target, into
# .cache/ghostty-vt-lib/<target> at the top of the repository, and print its path. A later cargo build with
# GHOSTTY_VT_LIB_DIR set to it skips Zig: Cargo runs build.rs again for each feature set and target folder, and each run
# would build the library again.
#
# Usage:
#   scripts/ghostty-vt/build-prefix.sh <target> [cargo]    cargo: the Cargo command, cargo by default
#
# A prefix whose key matches the lock, build.rs and the target is kept. A miss fetches with fetch.sh and builds in a
# target folder of its own, so a job's Cargo cache keeps no second copy. Progress goes to stderr; stdout gets the path.
# Windows builds its prefix through fetch.ps1 in .github/actions/setup-ghostty-vt.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
ROOT="$(cd "$SCRIPT_DIR/../.." && pwd -P)"
CRATE="$ROOT/core/crates/ghostty-vt-sys"

die() {
    echo "build-prefix.sh: $*" >&2
    exit 1
}

[ "$#" -ge 1 ] && [ "$#" -le 2 ] || die "usage: build-prefix.sh <target> [cargo]"
target="$1"
cargo="${2:-cargo}"
case "$target" in
    *-windows-msvc) die "$target builds on Windows, through scripts/ghostty-vt/fetch.ps1" ;;
esac

sha256() {
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum | cut -d ' ' -f 1
    else
        shasum -a 256 | cut -d ' ' -f 1
    fi
}

prefix="$ROOT/.cache/ghostty-vt-lib/$target"
key="$(cat "$CRATE/ghostty-vt.lock" "$CRATE/build.rs" | sha256) $target"
if [ -f "$prefix/.key" ] && [ "$(cat "$prefix/.key")" = "$key" ] && [ -f "$prefix/lib/libghostty-vt.a" ]; then
    echo "kept the libghostty-vt prefix for $target" >&2
    echo "$prefix"
    exit 0
fi

# Into .cache/ghostty-vt, where build.rs finds the tarballs and Zig with no variable set.
"$SCRIPT_DIR/fetch.sh" >/dev/null
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
echo "building libghostty-vt for $target, about 3 to 5 minutes" >&2
env -u GHOSTTY_VT_LIB_DIR CARGO_TARGET_DIR="$work/target" \
    "$cargo" build --locked -p ghostty-vt-sys --target "$target" --message-format=json >"$work/build.json"
out_dir="$(grep '"reason":"build-script-executed"' "$work/build.json" | grep '"package_id":"[^"]*ghostty-vt-sys' \
    | sed -n 's/.*"out_dir":"\([^"]*\)".*/\1/p')" || true
if [ -z "$out_dir" ] || [ ! -f "$out_dir/prefix/lib/libghostty-vt.a" ]; then
    die "cargo build -p ghostty-vt-sys left no prefix/lib/libghostty-vt.a in its out_dir '$out_dir'"
fi
rm -rf "$prefix"
mkdir -p "$(dirname "$prefix")"
cp -R "$out_dir/prefix" "$prefix"
printf '%s\n' "$key" >"$prefix/.key"
echo "$prefix"
