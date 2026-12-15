#!/bin/sh
# Builds the zig0.17 source RPM from zig0.17.spec and the sources it names, then the binary RPMs from it in Mock, as
# COPR builds them: Mock installs the BuildRequires into a fresh chroot of the container's release and architecture,
# then runs rpmbuild there with no network. rpmlint checks the spec and every package. Run it as root in a fresh,
# privileged Fedora container, as ../packaging/build-rpm.sh is.
# Usage: build-rpm.sh <output dir>
set -eu

if [ $# -ne 1 ]; then
    echo "usage: build-rpm.sh <output dir>" >&2
    exit 2
fi
here="$(cd "$(dirname "$0")" && pwd)"
mkdir -p "$1"
out="$(cd "$1" && pwd)"
top="$(mktemp -d)"
trap 'rm -rf "$top"' EXIT

# rpmlint reads the spec under en_US.UTF-8 and reports a missing locale as an error.
dnf install -y --setopt=install_weak_deps=False mock rpm-build rpmdevtools rpmlint glibc-langpack-en iproute util-linux

mkdir "$top/SOURCES"
spec="$top/zig0.17.spec"
cp "$here/zig0.17.spec" "$spec"
spectool --get-files --sources --directory "$top/SOURCES" "$spec"
cp "$here/APSL-2.0.txt" "$top/SOURCES/"
rpmbuild --define "_topdir $top" -bs "$spec"
srpm="$(find "$top/SRPMS" -name '*.src.rpm')"

# A container runs neither systemd-nspawn nor the podman that would pull Mock's bootstrap image, so Mock isolates
# with chroot alone.
set -- -r "fedora-$(rpm -E %fedora)-$(uname -m)" --isolation=simple --no-bootstrap-image
mock "$@" --init
mock "$@" --installdeps "$srpm"

# COPR builds in systemd-nspawn's private network, where Mock turns the network off for rpmbuild. Without nspawn
# Mock leaves it on, so the build runs in a network namespace of its own with only the loopback.
if ! unshare --net sh -euc 'ip link set lo up; ip route add default via 127.0.0.1; exec "$@"' offline \
    mock "$@" --no-clean --offline --resultdir "$top/result" --rebuild "$srpm"; then
    cp "$top/result/build.log" "$out/" || true
    exit 1
fi

cp "$top"/result/*.rpm "$top/result/build.log" "$out/"
ls -l "$out"
# Errors only, unlike TablePro's own spec: the warnings are about Zig's tree as upstream ships it.
rpmlint --rpmlintrc "$here/zig0.17.rpmlintrc" "$spec" "$top"/result/*.rpm
