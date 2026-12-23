---
paths:
  - "apple/Packages/TableProEditor/**/*"
  - "apple/TablePro/Theme/**/*"
  - "apple/TablePro/Views/Editor/**/*"
  - "apple/TablePro/Views/RowInspector/**/*"
  - "apple/TablePro/Views/Settings/Appearance/**/*"
  - "apple/TablePro/Views/Components/DesignSystem/**/*"
  - "apple/TablePro/Core/Windows/**/*Window*"
  - "apple/Packages/TableProCore/Sources/TableProTheme/**/*"
---

# Themes and the editor

A theme colors content: code, the grid, values, trees, diffs, diagrams, charts and the window behind them. Toolbars, sidebars, tabs, sheets, popovers, forms and Settings stay system.

## Using a color

- **Pick the slot by what you draw.** Code and values use `editor.*`. Records, schema objects, diagrams and charts use `dataGrid.*`. The space behind panes is `window.background`.
- **Pass the system color the view had before as the fallback**, so the app looks the same without a theme.
- **Read through the view's `ThemeScope`.** Only the theme editor's preview uses a fixed one.
- **Make the view follow a theme change.** A SwiftUI view observes `ThemeEngine.shared`, because SwiftUI caches `Color(nsColor:)`. An AppKit view that bakes a color redraws on `AppEvents.shared.themeChanged`.
- **Keep AppKit theme objects in a stored property** (`ThemeTextViewStyle`, `ThemeTableChrome`). One held in a local variable stops at the first theme change.
- **Don't theme the text of selectable rows.** It wouldn't turn white on the selection.
- **Chrome asks `ThemeBackdropState.isThemed`**, then uses `.paneBarBackground`, `.statusBarChrome()` or `.splitItemGlassBackground()`. It never reads a slot.
- `palette.color(_:otherwise:)` returns a new object each time, so don't compare the results.

## Windows

- A content window subclasses `ContentWindow`, which owns the titlebar, and its delegate forwards `windowDidFailToEnterFullScreen(_:)` to `fullScreenEntryDidFail()`.
- Ask `ThemeWindowBackdrop.canReachChrome` whether a theme can color the chrome. Don't check the macOS version yourself.
- The titlebar stays opaque before macOS 26 and in full screen. A transparent one draws wrong there.

## Adding or changing a slot

- `ThemeSlot` is the only list, and a slot nothing reads gets removed.
- A new slot raises `ThemeSchema.current` and records that number. A theme file is written at the oldest schema that holds its colors, so the previous stable can still read a theme that doesn't use the new slot.
- Refuse a file with a newer schema or an unknown key.
- Bundled themes have to pass `ThemeContrastTests`.

## Files and sync

- An imported or synced theme is untrusted. `ThemeFileImporter` and `ThemeCatalog.applyRemote` check its size and contents first.
- When a theme file changed on disk, the disk wins. Don't overwrite or recreate it.
- Theme files and the light and dark choice sync. Appearance mode and fonts stay on the device.
- `ThemeEngine` follows the catalog itself and never writes settings.

## The editor

- `EditorThemeFactory` builds the colors. Aliases and parameters use the text color, and keywords are bold.
- Code shown anywhere else highlights through `CodeBlockHighlighter`. Don't add a second highlighter.
- Code uses `editorFonts`. A stored value uses `ThemeEngine.valueFont`, so it looks the same in the grid, the inspector and a popover.
- `TableProEditor` still builds in Swift 5 mode. Moving it to Swift 6 is a change of its own.
