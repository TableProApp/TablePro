#!/bin/sh
# Makes rustc-X.Y and cargo-X.Y installable the way Launchpad finds them
# for the PPA build: from the series' own archive when it has them, and
# otherwise from ppa:rust-toolchain/staging, which the TablePro PPA
# depends on. Run as root in an Ubuntu container; installs nothing.
# Usage: add-rust-toolchain-ppa.sh <rust version, such as 1.97>
set -eu

if [ $# -ne 1 ]; then
    echo "usage: add-rust-toolchain-ppa.sh <rust version>" >&2
    exit 2
fi
exec "$(dirname "$0")/add-ppa.sh" "rustc-$1" rust-toolchain/staging rust-toolchain-staging.asc
