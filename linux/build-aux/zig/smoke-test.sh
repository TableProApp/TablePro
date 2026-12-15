#!/bin/sh
# Installs a zig0.17 .deb or .rpm, as root in a fresh Ubuntu or Fedora container, with only the dependencies it
# declares, and checks that zig0.17 is the Zig zig.lock pins and that it compiles, links and runs C and Zig, and a
# project through zig build, for the host.
# Usage: smoke-test.sh <zig0.17 .deb or .rpm>
set -eu

if [ $# -ne 1 ]; then
    echo "usage: smoke-test.sh <zig0.17 .deb or .rpm>" >&2
    exit 2
fi
here="$(cd "$(dirname "$0")" && pwd)"
package="$(cd "$(dirname "$1")" && pwd)/$(basename "$1")"

case "$package" in
*.deb)
    export DEBIAN_FRONTEND=noninteractive
    apt-get update
    apt-get install -y --no-install-recommends "$package"
    ;;
*.rpm)
    dnf install -y --setopt=install_weak_deps=False "$package"
    ;;
*)
    echo "smoke-test.sh: $package is neither a .deb nor an .rpm" >&2
    exit 2
    ;;
esac

file="$(awk '$1 == "zig-source" { print $2 }' "$here/zig.lock")"
want="${file#zig-}"
want="${want%.tar.xz}"
found="$(zig0.17 version)"
if [ "$found" != "$want" ]; then
    echo "smoke-test.sh: zig0.17 is Zig $found, zig.lock pins $want" >&2
    exit 1
fi

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
cd "$work"
export ZIG_GLOBAL_CACHE_DIR="$work/cache"
printf '#include <stdio.h>\nint main(void) { puts("c"); return 0; }\n' > hello.c
zig0.17 cc -o hello hello.c
[ "$(./hello)" = c ]
printf 'pub fn main() void {\n    @import("std").debug.print("zig\\n", .{});\n}\n' > hello.zig
[ "$(zig0.17 run hello.zig 2>&1)" = zig ]
mkdir project
(cd project && zig0.17 init && zig0.17 build test)
echo "smoke-test.sh: $(basename "$package") installs Zig $found, which builds and runs C, Zig and a zig build project"
