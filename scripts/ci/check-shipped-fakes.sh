#!/usr/bin/env bash
# Fails when something an app ships is built with tablepro-sync's `fakes`, which has a vault key nobody verified.
# The features are those of apple/scripts/build-core.sh, windows/src/TablePro.Interop/TablePro.Interop.csproj,
# android/ffi/build.gradle.kts. The Linux app doesn't link the crate.
set -euo pipefail

failed=0

check() {
  local app=$1 tree
  shift
  tree=$(cargo tree --locked --target all -e normal,build,features -i tablepro-sync "$@")
  if [[ $tree != *'tablepro-sync feature "default"'* ]]; then
    echo "$app: cargo tree shows no features of tablepro-sync, so this check can't tell" >&2
    failed=1
  elif [[ $tree == *'tablepro-sync feature "fakes"'* ]]; then
    echo "$app is built with the fakes of tablepro-sync:" >&2
    grep -A3 'tablepro-sync feature "fakes"' <<<"$tree" >&2
    failed=1
  else
    echo "$app: no fakes"
  fi
}

check macOS -p tablepro-ffi --no-default-features --features terminal,debugger
check iOS -p tablepro-ffi --no-default-features --features oracle
check Windows -p tablepro-ffi --features terminal
check Android -p tablepro-ffi --no-default-features \
  --features mongodb,mysql,postgres,redis,sqlite,tablepro-driver-sqlite/sqlcipher

exit "$failed"
