#!/usr/bin/env bash
#
# Download what core/crates/ghostty-vt-sys builds from: the libghostty-vt source and deps tarballs and the Zig for
# this host, each checked against the sha256 in core/crates/ghostty-vt-sys/ghostty-vt.lock, then unpack Zig.
#
# Usage:
#   scripts/ghostty-vt/fetch.sh [folder]    default: .cache/ghostty-vt at the top of the repository
#
# A file whose sha256 already matches is kept. Progress goes to stderr; stdout gets the KEY=value lines a caller
# exports, in the form "$GITHUB_ENV" takes. build.rs finds the default folder and its Zig without them.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
ROOT="$(cd "$SCRIPT_DIR/../.." && pwd -P)"
LOCK="$ROOT/core/crates/ghostty-vt-sys/ghostty-vt.lock"

die() {
    echo "fetch.sh: $*" >&2
    exit 1
}

[ "$#" -le 1 ] || die "usage: fetch.sh [folder]"
[ -f "$LOCK" ] || die "$LOCK is missing"

folder="${1:-$ROOT/.cache/ghostty-vt}"
mkdir -p "$folder"
folder="$(cd "$folder" && pwd -P)"

case "$(uname -s)" in
    Darwin) os=macos ;;
    Linux) os=linux ;;
    *) die "no Zig in the lock for $(uname -s); fetch.ps1 serves Windows" ;;
esac
case "$(uname -m)" in
    arm64 | aarch64) arch=aarch64 ;;
    x86_64 | amd64) arch=x86_64 ;;
    *) die "no Zig in the lock for $(uname -m)" ;;
esac

sha256() {
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum "$1" | cut -d ' ' -f 1
    else
        shasum -a 256 "$1" | cut -d ' ' -f 1
    fi
}

record() {
    local found
    found="$(awk -v name="$1" '$1 == name { print $2, $3, $4 }' "$LOCK")"
    [ -n "$found" ] || die "$LOCK has no $1 record"
    echo "$found"
}

fetch() {
    local file="$1" expected="$2" url="$3" target="$folder/$1"
    if [ -f "$target" ] && [ "$(sha256 "$target")" = "$expected" ]; then
        echo "kept $file" >&2
        return
    fi
    echo "downloading $url" >&2
    curl -fsSL --retry 3 -o "$target.part" "$url"
    local actual
    actual="$(sha256 "$target.part")"
    if [ "$actual" != "$expected" ]; then
        rm -f "$target.part"
        die "$file has sha256 $actual, the lock pins $expected"
    fi
    mv -f "$target.part" "$target"
    echo "checked $file" >&2
}

for name in ghostty-vt-source ghostty-vt-deps "zig-$arch-$os"; do
    read -r file hash url <<<"$(record "$name")"
    fetch "$file" "$hash" "$url"
done

read -r zig_archive _ _ <<<"$(record "zig-$arch-$os")"
zig_dir="$folder/${zig_archive%.tar.xz}"
zig="$zig_dir/zig"
want="${zig_archive%.tar.xz}"
want="${want##*-}"
if [ ! -x "$zig" ] || [ "$("$zig" version 2>/dev/null)" != "$want" ]; then
    echo "unpacking $zig_archive" >&2
    rm -rf "$zig_dir" "$zig_dir.part"
    mkdir "$zig_dir.part"
    tar -xJf "$folder/$zig_archive" -C "$zig_dir.part"
    mv "$zig_dir.part/${zig_archive%.tar.xz}" "$zig_dir"
    rmdir "$zig_dir.part"
fi
[ "$("$zig" version)" = "$want" ] || die "$zig is not Zig $want"

echo "GHOSTTY_VT_SOURCES=$folder"
echo "ZIG=$zig"
