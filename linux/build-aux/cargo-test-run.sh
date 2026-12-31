#!/bin/sh
# Runs the tests, and after a failure repeats each panic at the end of the log. Meson shows a failed test's last 100
# lines. A GTK test runs on GTK's own thread, so its panic is not in Cargo's list of failures at the end but where it
# happened, thousands of lines further up.
# Usage: cargo-test-run.sh <program> <argument>...
set -u

work=$(mktemp -d) || exit 1
trap 'rm -rf "$work"' EXIT

{
    "$@" 2>&1
    echo "$?" > "$work/status"
} | tee "$work/log"
status=$(cat "$work/status")

if [ "$status" -ne 0 ]; then
    printf '\nPanics in this run:\n'
    awk '
        /^thread .* panicked at / { lines = 15 }
        /^test .* \.\.\. / || /^note: run with/ { if (lines) print ""; lines = 0 }
        lines { print; lines-- }
        /^test .* \.\.\. FAILED$/ { print }
    ' "$work/log" | tail -n 60
fi
exit "$status"
