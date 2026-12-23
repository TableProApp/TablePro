#!/usr/bin/env bash
#
# Whether a screen pushed in a collapsed split view gets the environment set on the detail column's NavigationStack.
# On iOS 27 it doesn't: the split view collapses the stack into its own, so `.environment(object)` outside the inner
# NavigationStack reaches the stack's root and not what it pushes. A non-optional @Environment(T.self) read there traps
# with "No Observable object of type T found". RowDetailView takes its coordinator as a parameter for that reason.
#
# Usage: check-collapsed-split-environment.sh <booted iPhone simulator udid>
#
# Exit 0: the pushed screen misses the object, and injection on the destination fixes it (the app's assumption).
# Exit 2: the pushed screen inherits it (the parameter is no longer needed for this).
# Exit 1: injection does not help, or the probe did not run.

set -uo pipefail

[ $# -eq 1 ] || { sed -n '3,12p' "$0" >&2; exit 1; }
DEVICE="$1"
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
BUNDLE_ID=com.TablePro.probes.collapsed-split-environment
WORK="$(mktemp -d)"
trap 'xcrun simctl uninstall "$DEVICE" "$BUNDLE_ID" > /dev/null 2>&1; rm -rf "$WORK"' EXIT

APP="$WORK/CollapsedSplitProbe.app"
mkdir -p "$APP"
cat > "$APP/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleExecutable</key><string>CollapsedSplitProbe</string>
    <key>CFBundleIdentifier</key><string>$BUNDLE_ID</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleShortVersionString</key><string>1</string>
    <key>CFBundleVersion</key><string>1</string>
    <key>LSRequiresIPhoneOS</key><true/>
    <key>UILaunchScreen</key><dict/>
</dict>
</plist>
PLIST

if ! xcrun --sdk iphonesimulator swiftc -parse-as-library -swift-version 6 -target arm64-apple-ios18.0-simulator \
    "$ROOT/scripts/probes/collapsed-split-environment-probe.swift" -o "$APP/CollapsedSplitProbe" > "$WORK/build.log" 2>&1; then
    tail -40 "$WORK/build.log" >&2
    exit 1
fi
codesign --force --sign - "$APP" > /dev/null 2>&1
xcrun simctl install "$DEVICE" "$APP" || exit 1

# One evaluation without the object is enough to trap, so any `missing` decides.
pushed() {
    local seen
    seen="$(SIMCTL_CHILD_PROBE_MODE="$1" perl -e 'alarm 6; exec @ARGV' \
        xcrun simctl launch --console-pty --terminate-running-process "$DEVICE" "$BUNDLE_ID" 2>&1 \
        | tr -d '\r' | sed -n 's/^pushed=//p')"
    case "$seen" in
        *missing*) echo missing ;;
        *present*) echo present ;;
    esac
}

stack="$(pushed stack)"
split="$(pushed split)"
injected="$(pushed injected)"
echo "stack on its own: ${stack:-did not push}"
echo "stack in a collapsed split view: ${split:-did not push}"
echo "injected on the destination: ${injected:-did not push}"

[ "$stack" = present ] && [ "$injected" = present ] || exit 1
case "$split" in
    missing) exit 0 ;;
    present) exit 2 ;;
    *) exit 1 ;;
esac
