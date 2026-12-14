---
paths:
  - "apple/TablePro/Views/**/*"
  - "apple/TablePro/Theme/**/*"
  - "apple/TablePro/Core/Services/Infrastructure/*Window*"
  - "apple/TablePro/Core/Services/Infrastructure/Toolbar/**/*"
---

# Design

## Native means current

- **Build in the design language of the newest macOS the app runs on:** Liquid Glass on macOS 26 and 27, through public API, held next to Apple's own apps on the same macOS. Default controls stacked in a grey form are not native, they are unfinished. A screen that would look at home on macOS 12 is not done.
- **"Native only" is about how a view is built, not how much design goes into it.** Composing system controls with care (hierarchy, spacing, grouping, alignment, size) is expected, and so is a `ButtonStyle` or `ToggleStyle` that only combines system pieces. Never re-create a control from shapes, gestures or a web view, never imitate glass with a blur and an overlay, and never reach into a system view's subviews.
- **Glass and system styles are chrome**, so the theme rule holds unchanged (`theme.md`, Content, never chrome): no slot and no `.tint` reaches them, and a theme colors only the content under them.

## Glass and layers

- **Glass is the controls and navigation layer:** toolbars, sidebars, inspectors, floating bars and the buttons in them. Content (the grid, the editor, values, lists, forms, progress) sits on the window's own background, which `ThemeWindowBackdrop` and `DetailColumnBackdrop` own.
- **Glass comes from the system:** `.buttonStyle(.glass)` and `.glassProminent`, `glassEffect` on a custom control inside a `GlassEffectContainer` with the controls beside it, so they blend and morph together, and in AppKit `NSButton.BezelStyle.glass`, `NSGlassEffectView` with the content in its `contentView`, and `NSGlassEffectContainerView`. All are macOS 26.
- **No glass on content, no glass cards, no glass on glass.** A list filling a glass sidebar or inspector takes `.splitItemGlassBackground()`, never a material of its own.
- **A floating bar has no divider and no background of its own.** It is a `safeAreaBar`, and the automatic scroll edge effect separates it from content (AppKit `NSScrollEdgeEffectStyle`, 26.1). At rest no content sits under it.
- **Tabs or controls over the detail column's scrolling content sit in `SplitItemTopBar`:** the top accessory of the window's content split item (`NSSplitViewItemAccessoryViewController`), where AppKit draws the automatic edge. On macOS 27 a `safeAreaBar` draws no automatic edge under custom controls, so rows read through them.
- **Tabs in a bar sit in a track,** the one shape a bar places: one view behind the run in a system fill (`EditorTabTrack`, `secondarySystemFill`), capsule corners, no stroke and no shadow. The run sits 2 pt inside it, so the glass selection is raised in it, and the + stays outside. The system window tab bar, Xcode's editor bar and the segmented control's tabs role all draw this track, and in light mode glass over white content has nothing to show against. It sits behind the tabs, not the bar, so the bar still has no background of its own.
- **A split item accessory goes only on the window's own split view.** On a nested split view's item, and on the window's sidebar or inspector item over more than one scroll view, AppKit backs it with the hard edge: an opaque band over the glass, and a lighter one in a dark sheet. A bar there stacks above or below its content, as the sidebar's filter bar (`SidebarContainerViewController`), the trailing pane's header (`TrailingPaneHeaderView`) and the connection editor's tabs do.
- **Status that isn't a control isn't glass:** plain text and a system progress indicator. A toolbar item that only reports is unbordered (`isBordered = false`, SwiftUI `.sharedBackgroundVisibility(.hidden)`).

## Hierarchy and layout

- **One title per view, leading:** `.largeTitle.bold()` or `.title`, a short lead line in `.title3` with `.secondary`, then `.body`. Only the macOS text styles, never a point size.
- **A window or a sheet takes its content's size:** a hosting controller that sizes its window or sheet sets `sizingOptions = .preferredContentSize`, and a SwiftUI sheet uses `.presentationSizing(.fitted)` (15) with a minimum and an ideal size. No fixed frames with magic numbers. A hosting controller in a split item keeps `sizingOptions = []` (`split-views.md`).
- **Where the content titles itself, hide the drawn title** (`titleVisibility = .hidden`) and keep the title for the Window menu and VoiceOver. A content window's titlebar is `ContentWindow`'s (`theme.md`, Windows) and its title `WindowTitleResolver`'s (`connection-window.md`).
- **Give the layout room:** the system's spacing and margins. A dense stack of rows is a settings pane, not a first-run screen or a dialog.
- **The app icon shows once,** where the app introduces itself. Elsewhere a hierarchical SF Symbol heads a view.

## Controls

- **Primary flows use large controls.** Setup, onboarding and empty states use `.controlSize(.extraLarge)` (AppKit `controlSize = .extraLarge`), 36 pt on macOS 27. Everyday windows use the size their peers in Apple's apps use.
- **One prominent action per view, on the trailing side, and it is the default button:** `.buttonStyle(.glassProminent)` with `.keyboardShortcut(.defaultAction)`, or in AppKit the `"\r"` key equivalent, which takes the prominent tint by itself. Secondary actions are `.glass` at the same size. Style marks the primary, not size, and capsule shapes stay automatic. A sheet's buttons sit in `DialogFooter`.
- **A choice between a few options is a stack of large toggle buttons, not radio rows:** `ChoiceTiles`, each a `Toggle` with `.toggleStyle(.button)`, a `Label` with a symbol, a title and a detail line, `.buttonSizing(.flexible)` and `.buttonBorderShape(.roundedRectangle)`. The detail keeps the label color, since `.secondary` on the selected fill is blue on blue.
- **A sheet's fields take their style from their count:** up to about four sit in a columns form (`.formStyle(.columns)`) with colon labels ("Name:") and bezeled fields, as Disk Utility's short dialogs do; a longer sheet is a grouped form with sections, as the connection editor is. Every text field shows a prompt ("Required", "Optional" or an example), since an empty grouped field has no edge. A fitted sheet is resizable and keeps the size it opened at (measured on macOS 27), so a sheet whose content loads after it opens gives `fittedSheet` a minimum height that holds the loaded content.
- **Read-only code is a `CodeViewer` with no bar of its own:** Edit > Copy and Find come from its text view, View > Zoom sizes it, and a pane showing an object's source registers it with `showsCode(_:)` so File > Save As exports it and File > Open in New Query Tab copies it into an editor.
- **The control fits the choice:** a segmented picker for a mode (`.viewSwitcherStyle()` for switching views), a pop-up or menu for many options, a switch for on and off, a list with selection for items.
- **Every empty, failed or unavailable state shows its next action** in a `ContentUnavailableView`, through `UnavailableStateView` until the deployment target reaches macOS 14.
- **A value popover is a `PopoverEditorShell`:** the column as its heading with the type in the server's words (and a date's zone), the editor, then Cancel and Done; Done stages, since Save names the database write. A click outside stages what was typed and only Cancel or Escape drops it (HIG Popovers). A popover with a value window detaches into it by drag and offers Open in Window in its footer; no pop-out icons.
- **A column type is typed in a `TypeField`:** free text with the engine's types and the database's own, User-Defined first, as the system's grouped suggestions (`textInputSuggestions`, macOS 15; the same list as a pull-down beside the field before it). The grid's type popover is a list the search field moves through with the arrow keys, the column's type checked, Return setting what is typed when no row is selected.
- **A change to a table's definition waits for Save:** columns, keys, indexes, the table's properties and its triggers stage into the tab's `PendingChangesBar`, and so do a user type's and an ER diagram's edits, which the inspector makes with the Structure editor's own form.
- **A window a command opens beside the connection window is a `SecondaryWindowShell`:** full-size content under a unified toolbar that holds its mode switcher and commands, titled by what it shows with where it came from as the subtitle, and its editor first responder. The value windows, a data file, Compare & Sync, the theme editor, MCP Activity and Acknowledgements are this shell; one with a list beside its content puts both on a split view controller, and a bar over the content sits in `SplitItemTopBar`.
- **A command that needs a value asks in a small sheet, never an alert with a bare field:** a columns form with the field labeled, a verb primary, and a preview of the result where the command reshapes data (a data file's Split and Merge). An edit Undo restores asks nothing.

## Messages

- **Where a message goes:** the state of something on screen is a `NoticeBar` in that pane, and one about the whole connection sits in the content column's top accessory; a pane that failed or is unavailable is a `StatePane` with its next action; a failed command is an alert from `ErrorPresentation` with its fix as a button and the codes under Show Details; a decision that cannot be undone is an alert; a secret is an alert sheet with a secure field. An alert never only informs, and nothing alerts at launch.
- **Every alert is an `AlertKind` built by `AlertHelper`**, and SwiftUI views reach the same path through `.messageAlert` and `.errorAlert`, so no caller sets a key equivalent. A command the person chose keeps Return on a plain verb (HIG Alerts, the Empty Trash rule); a loss they did not choose is red with no default; a request someone else made has no default and its refusal takes Escape; "always" is the alert's suppression checkbox. The caution badge is only for a failure that may have lost data.
- **Copy:** a failure title is a title-case fragment, "Couldn't Save “orders”"; a confirmation a short question, "Delete “orders”?"; a permission "Allow “Cursor” to Access “Shop”?" with Allow and Don’t Allow; names in curly quotes; Cancel titled Cancel; no message that explains the buttons. `scripts/ci/check-string-catalogs.py` holds the failure pattern and the quotes over the catalog.

## Shape, symbols, color, motion

- **Corners follow their container:** `ConcentricRectangle` or `.rect(corners: .concentric(minimum:))` (26), and in AppKit `cornerConfiguration` with `.containerConcentric` (27). No fixed radius near a window's edge, no hand-drawn border.
- **SF Symbols render hierarchical or monochrome.** A symbol effect such as `.drawOn` marks a state that changed, never decoration.
- **Color only where it means something:** the accent on the primary action and the selection, drawn by the system, the color a user gave a connection, and the Support TablePro heart in `.systemPink` (`hierarchicalColor`), the sponsor color people know from GitHub, shown only to someone who has not paid. Nothing is told by color alone. No decorative color, gradients, drop shadows or capsule badges.
- **Motion comes from the system:** glass morphing through `glassEffectID`, symbol effects, system transitions. Animate through `withMotion` or `.motionAnimation`, which read Reduce Motion and leave a crossfade or no motion under it.

## macOS 13 to 25

- **The newest macOS gets the full design, an older one the same layout in its own system styles,** never a second, old-looking design.
- **One helper per fallback** holds the `#available` check and the closest system style, as `UnavailableStateView`, `.viewSwitcherStyle()` and `QuickSwitcherSurface` do. A view never branches on the OS itself, and a swap a second view needs moves into a shared helper in `Views/Components` (a control) or `Theme` (a surface).
- **The closest fallbacks:**
  - `.glassProminent` and `.glass`: `.borderedProminent` and `.bordered`.
  - `.controlSize(.extraLarge)`: `.large` on macOS 13, where it doesn't exist.
  - `glassEffect` on a custom control: the system material in the same shape through `themeMaterial(_:_:in:)`, as `DiagramZoomToolbar` does. `GlassEffectContainer`: its content alone.
  - `safeAreaBar`: `safeAreaInset`.
  - `NSSplitViewItemAccessoryViewController`: the bar stacked above the content, in `SplitItemTopBar`.
  - A concentric shape: `RoundedRectangle(cornerRadius:style: .continuous)`, the one place a fixed radius stays.
  - `.buttonSizing(.flexible)`: the label at `.frame(maxWidth: .infinity)`.
  - `.presentationSizing(.fitted)`: the hosting controller's preferred content size.
  - A symbol effect newer than the OS: none.
- **A macOS 27 API sits behind `#if SDK_MACOS_27` and `if #available(macOS 27.0, *)`** (`apple/CONTRIBUTING.md`, Xcode), as `.viewSwitcherStyle()` does.

## How a screen gets made

1. **Specimen first.** For a new or redone screen, put 2 to 4 variants of the candidate system controls side by side in a SwiftUI preview or a small test window, capture them in light and dark, and pick by looking.
2. **Build the chosen variant** and check it on the real running window, not only a preview or an offscreen render.
3. **Check every variant:** light, dark, a theme set and unset, the inactive window (`appearsActive`), Reduce Transparency, Increase Contrast (`colorSchemeContrast`) and, on macOS 27, Show Borders (`accessibilityShowBorders`). VoiceOver reads every control's name, value and state, a group of choice toggles is a contained element, focus lands on the first thing to do, and Return and Escape do what the buttons say.
4. **Compare before review.** Put a screenshot next to the closest screen of one of Apple's apps on the same macOS (System Settings, Xcode, Games, Passwords, Journal, Preview, Setup Assistant) and fix what looks older, denser or flatter.
5. **The PR carries** before and after screenshots in light and dark (`.claude/skills/fix-issue/SKILL.md`, Phase 6), the variants considered and why this one won, and the comparison.

Review asks whether the screen would look at home in Apple's own apps on macOS 26 or 27. If not, it is not done.
