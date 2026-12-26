#!/usr/bin/env bash
set -euo pipefail

# Draws the alternate Dock icons in TablePro/Resources/DockIcons from TablePro/AppIcon.icon.
#
# Usage: apple/scripts/generate-dock-icons.sh
#
# Run it after AppIcon.icon changes, or to add an icon, and commit the result. Each icon is the app
# icon with other colors, so the shape and the scale stay the same. Keep the brand's orange in every
# one: without it the icon is a database like any other.
#
# An icon's name is saved on people's Macs, and the Dock can keep an older plug-in loaded until the
# next login. So add names, but never rename or reuse one that shipped.

cd "$(dirname "$0")/.."

SOURCE=TablePro/AppIcon.icon
OUT=TablePro/Resources/DockIcons
ORANGE="$(plutil -extract fill.automatic-gradient raw -o - "$SOURCE/icon.json")"

WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT

# draw <name> <background, as an icon.json fill>
draw() {
    local name="$1" background="$2" dir="$WORK/$1"
    mkdir -p "$dir/out"
    cp -R "$SOURCE" "$dir/AppIcon.icon"
    plutil -replace fill -json "$background" "$dir/AppIcon.icon/icon.json" 2> /dev/null \
        || plutil -replace fill -string "$background" "$dir/AppIcon.icon/icon.json"
    plutil -replace groups.0.layers.0.fill -json "{\"solid\": \"$ORANGE\"}" "$dir/AppIcon.icon/icon.json"
    # At the app icon's 0.5, too much of the background shows through and the orange fades.
    plutil -replace groups.0.translucency.value -float 0.3 "$dir/AppIcon.icon/icon.json"

    # Without "all", actool leaves most sizes out of the .icns.
    xcrun actool "$dir/AppIcon.icon" --compile "$dir/out" --app-icon AppIcon --platform macosx \
        --minimum-deployment-target 13.0 --standalone-icon-behavior all \
        --output-partial-info-plist "$dir/partial.plist" > "$dir/actool.log" \
        || { cat "$dir/actool.log" >&2; exit 1; }

    # Nothing draws the icon larger than 128 points, and the 512-point images are most of the file.
    iconutil -c iconset -o "$dir/icon.iconset" "$dir/out/AppIcon.icns"
    rm "$dir/icon.iconset/"icon_512x512*.png
    iconutil -c icns -o "$OUT/DockIcon-$name.icns" "$dir/icon.iconset"
    echo "$OUT/DockIcon-$name.icns $(stat -f %z "$OUT/DockIcon-$name.icns") bytes"
}

# Paper, from the brand colors.
draw white '{"automatic-gradient": "srgb:0.96078,0.94510,0.91765,1.00000"}'
# What macOS puts behind the app icon in its Dark icon style.
draw black system-dark
