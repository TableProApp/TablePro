#!/bin/sh
# Builds the Ubuntu and Fedora packages from the committed tree the way CI
# does, each step in a fresh container: the source tarballs in
# ubuntu:26.04; the Debian source package for each Ubuntu series and its
# binaries, built offline by build-deb.sh; the .rpm in a Fedora release;
# and each package installed and started in another fresh container. The
# steps write to a container volume that is removed at the end, and the
# packages land in <output dir>.
# Usage: build-packages.sh deb|rpm|all <output dir> [series...]
# The series default to resolute and the Fedora release to 44, which
# FEDORA changes. CONTAINER_ENGINE picks docker (the default) or podman.
# ZIG_PACKAGES names a folder of zig0.17 packages (build-aux/zig) for those:
# the packages then have the terminal, and the smoke tests require it.
set -eu

usage() {
    echo "usage: build-packages.sh deb|rpm|all <output dir> [series...]" >&2
    exit 2
}

engine="${CONTAINER_ENGINE:-docker}"
fedora="${FEDORA:-44}"
[ $# -ge 2 ] || usage
which="$1"
case "$which" in
deb | rpm | all) ;;
*) usage ;;
esac
mkdir -p "$2"
out="$(cd "$2" && pwd)"
shift 2
if [ $# -eq 0 ]; then
    set -- resolute
fi

here="$(cd "$(dirname "$0")" && pwd)"
root="$(cd "$here/../.." && pwd)"
repo="$(git -C "$root" rev-parse --show-toplevel)"
git_dir="$(git -C "$root" rev-parse --path-format=absolute --git-common-dir)"

terminal=""
zig=""
if [ -n "${ZIG_PACKAGES:-}" ]; then
    terminal=--terminal
    zig="$(cd "$ZIG_PACKAGES" && pwd)"
    export ZIG_PACKAGES="$zig"
fi

volume="tablepro-packages-$$"
"$engine" volume create "$volume" >/dev/null
trap '"$engine" volume rm -f "$volume" >/dev/null' EXIT

# Paths stay the same inside the containers, so a worktree's .git file
# still points at its repository. Not read-only: make-dist.sh's status
# check refreshes the index. The Zig packages go to /zig, since they may
# sit in the output folder.
# run [--privileged] <image> <command>...
run() {
    privileged=""
    if [ "$1" = --privileged ]; then
        privileged=yes
        shift
    fi
    image="$1"
    shift
    "$engine" run --rm ${privileged:+--privileged} -e TMPDIR=/build -v "$volume:/build" \
        -v "$repo:$repo" -v "$git_dir:$git_dir" -v "$out:$out" \
        ${zig:+-v "$zig:/zig:ro" -e ZIG_PACKAGES=/zig} -w "$root" "$image" "$@"
}

run ubuntu:26.04 "$here/make-sources.sh" --install-deps "$out/sources"
dist="$(find "$out/sources" -name 'tablepro-*.tar.xz' ! -name '*-vendor.tar.xz')"
vendor="$(find "$out/sources" -name 'tablepro-*-vendor.tar.xz')"

if [ "$which" != rpm ]; then
    run ubuntu:26.04 "$here/build-source.sh" --install-deps "$dist" "$vendor" "$out/source" "$@"
    for changes in "$out"/source/*_source.changes; do
        series="$(sed -n 's/^Distribution: //p' "$changes")"
        "$here/build-deb.sh" "${changes%_source.changes}.dsc" "$out/deb/$series"
        run "ubuntu:$series" "$here/smoke-test.sh" $terminal "$(find "$out/deb/$series" -name 'tablepro_*.deb')" \
            "$root/po/LINGUAS"
    done
fi
if [ "$which" != deb ]; then
    run --privileged "fedora:$fedora" "$here/build-rpm.sh" "$dist" "$vendor" "$out/rpm"
    run "fedora:$fedora" "$here/smoke-test.sh" $terminal \
        "$(find "$out/rpm" -name 'tablepro-[0-9]*.rpm' ! -name '*.src.rpm')" "$root/po/LINGUAS"
fi
