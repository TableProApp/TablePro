#!/bin/sh
# Builds the zig0.17 Debian source package for each Ubuntu series named, unsigned, from Zig's source tarball, which
# it downloads unless --tarball names one, and checks against zig.lock either way. A maintainer signs the
# _source.changes with debsign and uploads it with dput (linux/docs/releasing.md, The Zig packages).
#
# --install-deps first installs, as root in a throwaway Ubuntu container, the tools this needs. --revision counts
# uploads of one Zig version to the PPA, 1 when not given.
# Usage: build-source.sh [--install-deps] [--revision N] [--tarball FILE] <output dir> <series>...
set -eu

usage() {
    echo "usage: build-source.sh [--install-deps] [--revision N] [--tarball FILE] <output dir> <series>..." >&2
    exit 2
}

here="$(cd "$(dirname "$0")" && pwd)"
revision=1
tarball=""
while [ $# -gt 0 ]; do
    case "$1" in
    --install-deps)
        export DEBIAN_FRONTEND=noninteractive
        apt-get update
        apt-get install -y --no-install-recommends ca-certificates curl devscripts distro-info dpkg-dev xz-utils
        shift
        ;;
    --revision)
        [ $# -ge 2 ] || usage
        revision="$2"
        shift 2
        ;;
    --tarball)
        [ $# -ge 2 ] || usage
        tarball="$2"
        shift 2
        ;;
    *) break ;;
    esac
done
[ $# -ge 2 ] || usage
case "$revision" in
    "" | *[!0-9]* | 0*) usage ;;
esac

record="$(awk '$1 == "zig-source" { print $2, $3, $4 }' "$here/zig.lock")"
[ -n "$record" ] || {
    echo "build-source.sh: $here/zig.lock has no zig-source record" >&2
    exit 1
}
read -r file sha256 url <<EOF
$record
EOF
version="${file#zig-}"
version="${version%.tar.xz}"

mkdir -p "$1"
out="$(cd "$1" && pwd)"
shift

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
if [ -z "$tarball" ]; then
    tarball="$work/$file"
    curl -fsSL --retry 3 --proto '=https' -o "$tarball" "$url"
fi
actual="$(sha256sum "$tarball" | cut -d ' ' -f 1)"
if [ "$actual" != "$sha256" ]; then
    echo "build-source.sh: $tarball has sha256 $actual, zig.lock pins $sha256" >&2
    exit 1
fi

orig="$work/zig0.17_$version.orig.tar.xz"
cp "$tarball" "$orig"
src="$work/zig0.17-$version"
mkdir "$src"
tar -xf "$orig" -C "$src" --strip-components=1
cp -R "$here/debian" "$src/debian"
maintainer="$(sed -n 's/^Maintainer: //p' "$src/debian/control")"
if [ "$revision" = 1 ]; then
    message="Zig $version, for the TablePro packages' terminal."
else
    message="Packaging update of Zig $version, upload $revision."
fi

for series in "$@"; do
    release="$(ubuntu-distro-info --series "$series" --release | cut -d ' ' -f 1)"
    rm -f "$src/debian/changelog"
    (
        cd "$src"
        DEBEMAIL="$maintainer" dch --create --package zig0.17 \
            --newversion "$version-0ppa$revision~$release" \
            --distribution "$series" --force-distribution --urgency medium \
            "$message"
        dpkg-buildpackage -S -sa -d -nc -us -uc -I -i
    )
done

for built in "$work"/*; do
    if [ -f "$built" ] && [ "$built" != "$tarball" ]; then
        cp "$built" "$out/"
    fi
done
ls -l "$out"
