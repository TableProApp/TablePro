#!/bin/sh
# Downloads the libghostty-vt source and deps tarballs that ghostty-vt.lock pins into <dir>, each checked against its
# sha256: a package with the terminal builds libghostty-vt from them, offline (core ADR 0132).
# Usage: fetch-ghostty-vt.sh <ghostty-vt.lock> <dir>
set -eu

if [ $# -ne 2 ]; then
    echo "usage: fetch-ghostty-vt.sh <ghostty-vt.lock> <dir>" >&2
    exit 2
fi
lock="$1"
names="ghostty-vt-source ghostty-vt-deps"

records() {
    awk -v name="$1" '$1 == name { print $2, $3, $4 }' "$lock"
}

sha256() {
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum "$1" | cut -d ' ' -f 1
    else
        shasum -a 256 "$1" | cut -d ' ' -f 1
    fi
}

for name in $names; do
    if [ "$(records "$name" | grep -c .)" -ne 1 ]; then
        echo "fetch-ghostty-vt.sh: $lock must hold exactly one $name record" >&2
        exit 1
    fi
done

mkdir -p "$2"
for name in $names; do
    read -r file sha256 url <<RECORD
$(records "$name")
RECORD
    curl -fsSL --retry 3 --proto '=https' -o "$2/$file" "$url"
    if [ "$(sha256 "$2/$file")" != "$sha256" ]; then
        echo "fetch-ghostty-vt.sh: $url does not have the sha256 $lock pins" >&2
        exit 1
    fi
done
