#!/usr/bin/env bash
# Fails when something an app ships is built with the `fakes` feature of a core crate. Those are for tests: one of
# tablepro-sync's makes a vault key nobody verified.
# The features are those of apple/scripts/build-core.sh, windows/src/TablePro.Interop/TablePro.Interop.csproj,
# android/ffi/build.gradle.kts and linux/crates/app/meson.build.
set -euo pipefail

with_fakes=$(grep -l '^fakes = ' core/crates/*/Cargo.toml core/crates/*/*/Cargo.toml | xargs sed -n 's/^name = "\(.*\)"/\1/p' | sort | tr '\n' ' ')
linked='tablepro-account tablepro-session tablepro-sync tablepro-sync-host '
if [[ $with_fakes != "$linked" ]]; then
  echo "The crates with fakes are now: ${with_fakes% }. Name them in $0, for each app that links them." >&2
  exit 1
fi

failed=0

# check <app> <crates it links> <cargo arguments>
check() {
  local app=$1 crates=$2 crate tree
  shift 2
  for crate in $crates; do
    if ! tree=$(cargo tree --locked --target all -e normal,build,features -i "$crate" "$@"); then
      failed=1
    elif [[ $tree != *"$crate feature \"default\""* ]]; then
      echo "$app: cargo tree shows no features of $crate, so this check can't tell" >&2
      failed=1
    elif [[ $tree == *"$crate feature \"fakes\""* ]]; then
      echo "$app is built with the fakes of $crate:" >&2
      grep -A3 "$crate feature \"fakes\"" <<<"$tree" >&2
      failed=1
    else
      echo "$app: no fakes of $crate"
    fi
  done
}

check macOS "$linked" -p tablepro-ffi --no-default-features --features terminal,debugger
check iOS "$linked" -p tablepro-ffi --no-default-features --features oracle
check Windows "$linked" -p tablepro-ffi --features terminal
check Android "$linked" -p tablepro-ffi --no-default-features \
  --features mongodb,mysql,postgres,redis,sqlite,tablepro-driver-sqlite/sqlcipher
check Linux 'tablepro-account tablepro-session' -p tablepro

exit "$failed"
