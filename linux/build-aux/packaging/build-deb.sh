#!/bin/sh
# Builds the binary packages from a source package the way Launchpad does,
# and checks the source and binary packages with lintian. Each step runs
# in a fresh container of the source's Ubuntu series:
#
# 1. with network, it downloads the build dependencies the .dsc declares
#    from the archive and, where the archive lacks them, the toolchain from
#    ppa:rust-toolchain/staging and Zig from ppa:tablepro/zig, and lintian;
# 2. with no network, it installs only the build dependencies, unpacks the
#    source and runs every Meson suite inside dpkg-buildpackage, as a user
#    that is not root;
# 3. with no network, it installs lintian and runs it, failing on a warning.
#
# Only the first step reaches the archive. A check that downloaded lintian
# after the build failed whenever the archive was down by then.
#
# Unlike Launchpad, the build runs the C and C++ compilers through ccache,
# which nothing in the package declares. The tests build every crate again
# in another Cargo profile, and ccache hands back DuckDB's objects from the
# package's build instead of compiling its C++ a second time.
#
# The steps share a container volume that is removed at the end, so the
# build never writes into a container's own layer.
# Usage: build-deb.sh <package_V.dsc> <output dir>
# CONTAINER_ENGINE picks docker (the default) or podman. UBUNTU_IMAGE names
# the image the steps run in, ubuntu by default, tagged with the series.
# ZIG_PACKAGES names a folder of zig0.17 .debs (linux/build-aux/zig): the
# build then takes the one for its series from it rather than the PPA.
# SKIP_TESTS=1 builds without the Meson suites, for a change CI tests elsewhere.
set -eu

here="$(cd "$(dirname "$0")" && pwd)"

download() {
    rust="$(grep -o 'rustc-[0-9][0-9.]*' "$1" | head -n 1)"
    # zig0.17 builds with no Rust.
    if [ -n "$rust" ]; then
        "$here/add-rust-toolchain-ppa.sh" "${rust#rustc-}"
        if [ ! -d /zig ]; then
            "$here/add-ppa.sh" zig0.17 tablepro/zig tablepro-ppa.asc
        fi
    else
        apt-get update
    fi
    # copy:, unlike file:, puts the packages in the archives folder the build installs from. Only this series'
    # zig0.17, whose version ends in ~YY.MM: apt would take a later series' over it.
    if [ -d /zig ]; then
        # shellcheck source=/dev/null
        . /etc/os-release
        mkdir -p /build/zig-repo
        cp /zig/zig0.17_*~"$VERSION_ID"_*.deb /build/zig-repo/
        apt-get install -y --no-install-recommends apt-utils
        (cd /build/zig-repo && apt-ftparchive packages . > Packages && apt-ftparchive release . > Release)
        echo 'deb [trusted=yes] copy:/build/zig-repo ./' > /etc/apt/sources.list.d/zig.list
        apt-get update
    fi
    mkdir -p /build/debs/partial /build/lintian/partial
    apt-get build-dep -y --download-only -o Dir::Cache::Archives=/build/debs "$1"
    apt-get install -y --download-only --no-install-recommends -o Dir::Cache::Archives=/build/debs ccache
    apt-get install -y --download-only --no-install-recommends -o Dir::Cache::Archives=/build/lintian lintian
}

build() {
    apt-get install -y --no-install-recommends /build/debs/*.deb
    # ccache links the compilers it finds when it is set up, and dpkg sets up
    # the c++ and cc alternatives after it in the same install.
    update-ccache-symlinks
    useradd --create-home builder
    mkdir /build/work /build/ccache
    chown builder /build/work /build/ccache
    # runuser opens a PAM session, which gives the build the limits of a
    # login that is not root, 1024 open files among them. Launchpad passes
    # the builder's CPU count the same way as here.
    status=0
    # shellcheck disable=SC2016 # the inner sh expands $1
    runuser -u builder -- env HOME=/home/builder DEB_BUILD_OPTIONS="parallel=$(nproc)${SKIP_TESTS:+ nocheck}" \
        PATH="/usr/lib/ccache:$PATH" CCACHE_DIR=/build/ccache \
        sh -euc 'cd /build/work && dpkg-source -x "$1" src && cd src && dpkg-buildpackage -b -us -uc' sh "$1" ||
        status=$?
    runuser -u builder -- env CCACHE_DIR=/build/ccache ccache --show-stats || true
    # Meson prints only the end of a failed suite's log, so the whole log
    # is kept beside the packages.
    if [ "$status" -ne 0 ]; then
        find /build/work/src -path '*/meson-logs/testlog.txt' -exec cp {} /out/ \;
        exit "$status"
    fi
    for file in /build/work/*.deb /build/work/*.ddeb /build/work/*.buildinfo /build/work/*.changes; do
        if [ -e "$file" ]; then
            cp "$file" /out/
        fi
    done
}

check() {
    apt-get install -y --no-install-recommends /build/lintian/*.deb
    version="$(basename "$1" _source.changes)"
    lintian --fail-on error,warning --display-info "$1" /out/"$version"_*.changes
}

if [ "${1:-}" = "--step" ]; then
    export DEBIAN_FRONTEND=noninteractive TMPDIR=/build/tmp
    mkdir -p "$TMPDIR"
    chmod 1777 "$TMPDIR"
    case "$2" in
    download) download "$3" ;;
    build) build "$3" ;;
    check) check "$3" ;;
    esac
    exit 0
fi

if [ $# -ne 2 ]; then
    echo "usage: build-deb.sh <package_V.dsc> <output dir>" >&2
    exit 2
fi
engine="${CONTAINER_ENGINE:-docker}"
source_dir="$(cd "$(dirname "$1")" && pwd)"
dsc="$(basename "$1")"
changes="${dsc%.dsc}_source.changes"
series="$(sed -n 's/^Distribution: //p' "$source_dir/$changes")"
image="${UBUNTU_IMAGE:-ubuntu}:$series"
mkdir -p "$2"
out="$(cd "$2" && pwd)"

zig=""
if [ -n "${ZIG_PACKAGES:-}" ]; then
    zig="$(cd "$ZIG_PACKAGES" && pwd)"
fi

volume="tablepro-deb-$$"
"$engine" volume create "$volume" >/dev/null
trap '"$engine" volume rm -f "$volume" >/dev/null' EXIT

step() {
    if [ "$1" = offline ]; then
        shift
        set -- --network none "$image" /packaging/build-deb.sh --step "$@"
    else
        set -- "$image" /packaging/build-deb.sh --step "$@"
    fi
    if [ -n "$zig" ]; then
        set -- -v "$zig:/zig:ro" "$@"
    fi
    "$engine" run --rm -e "SKIP_TESTS=${SKIP_TESTS:-}" -v "$volume:/build" -v "$here:/packaging:ro" -v "$source_dir:/source:ro" \
        -v "$out:/out" "$@"
}

step download "/source/$dsc"
step offline build "/source/$dsc"
step offline check "/source/$changes"
ls -l "$out"
