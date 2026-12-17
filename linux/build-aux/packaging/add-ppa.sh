#!/bin/sh
# Makes a build dependency installable the way Launchpad finds it for the
# PPA build: from the series' own archive when it has it, and otherwise from
# a PPA the TablePro PPA depends on. Run as root in an Ubuntu container;
# installs nothing.
# Usage: add-ppa.sh <package> <owner/ppa> <the PPA's key beside this script>
set -eu

if [ $# -ne 3 ]; then
    echo "usage: add-ppa.sh <package> <owner/ppa> <key file>" >&2
    exit 2
fi
here="$(cd "$(dirname "$0")" && pwd)"
name="$(basename "$3" .asc)"

apt-get update
if apt-cache show "$1" >/dev/null 2>&1; then
    exit 0
fi

# The key is committed, so no run trusts a key it fetched. apt checks
# InRelease against it, which makes plain HTTP as safe as the archive's
# own sources, and the base image has no CA bundle for HTTPS.
# shellcheck source=/dev/null
. /etc/os-release
mkdir -p /etc/apt/keyrings
cp "$here/$3" "/etc/apt/keyrings/$name.asc"
cat > "/etc/apt/sources.list.d/$name.sources" <<EOF
Types: deb
URIs: http://ppa.launchpadcontent.net/$2/ubuntu/
Suites: $VERSION_CODENAME
Components: main
Signed-By: /etc/apt/keyrings/$name.asc
EOF
apt-get update
if ! apt-cache show "$1" >/dev/null 2>&1; then
    echo "add-ppa.sh: neither $VERSION_CODENAME nor ppa:$2 has $1" >&2
    exit 1
fi
