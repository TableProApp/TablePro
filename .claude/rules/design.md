---
paths:
  - "apple/TablePro/Views/**/*"
  - "apple/TablePro/Theme/**/*"
  - "apple/TablePro/Core/Windows/**/*Window*"
  - "apple/TablePro/Core/Windows/Toolbar/**/*"
  - "apple/TablePro/ViewModels/**/*"
  - "apple/TablePro/Core/App/**/*"
  - "apple/TablePro/Core/Windows/**/*"
  - "apple/TablePro/Core/Prompts/**/*"
  - "apple/Packages/TableProEditor/**/*"
  - "apple/TablePro/Views/Welcome/**/*"
  - "apple/TablePro/ViewModels/WelcomeViewModel*.swift"
  - "apple/Packages/TableProCore/Sources/TableProConnectionLibrary/**/*"
  - "apple/TablePro/**/*Split*.swift"
---

# Views on the Mac

Use the control AppKit or SwiftUI already has, the way Apple documents it, in the look of the macOS it runs on. When you're not sure how a screen should look, open the closest one in an Apple app on the same macOS and compare. Colors that come from a theme: `.claude/rules/theme.md`.

## Layout

- **Glass belongs to controls and navigation**: toolbars, sidebars, inspectors, floating bars. Content such as the grid, the editor, lists and forms sits on the window's background. Don't put glass on content or on other glass.
- **Take glass from the system** (`.buttonStyle(.glass)`, `glassEffect` in a `GlassEffectContainer`, `NSGlassEffectView`). Don't imitate it with a blur.
- **A bar over scrolling content goes in `SplitItemTopBar`**, and only on the window's own split view. On a nested split view AppKit draws an opaque band behind it, so stack the bar above the content there. In an inspector, pass `blendsIntoItem`, or the bar is a white band across its material.
- **A window or sheet takes its content's size**: `sizingOptions = .preferredContentSize`, or `.presentationSizing(.fitted)` for a SwiftUI sheet. A fitted sheet keeps the height it opened at. One whose content changes while it's open uses `.resizingSheet(width:)`, or a minimum height that fits it.
- **A hosting controller inside a split item, a cell or a sized container sets `sizingOptions = []`.** Otherwise its content's minimum width locks the window's dividers.
- **A split item's `holdingPriority` stays below 490**, or its divider can't be dragged. Use `.splitPaneHolding`.
- **A split view under SwiftUI subclasses `ResizeCursorSplitViewController`**, or the divider never shows the resize cursor.

## Controls

- **One main action per view**, on the trailing side, and it's the default button. A sheet's buttons go in `DialogFooter`.
- **A choice between two to five options** is radio buttons, or `ChoiceTiles` when each one needs a picture or a sentence. More options are a pop-up button.
- **On or off** is a small switch in a grouped form and a checkbox everywhere else. A setting that depends on another is indented under it. Don't turn a checkbox into a switch for its looks.
- **Switching what a pane shows** is a segmented control in a toolbar or an inspector, with at most seven segments, all text or all images. In the main area it's a tab view.
- **A sheet with up to about four fields** is a columns form with labels like "Name:". A longer one is a grouped form. Every text field shows a prompt.
- **A command that needs a value** opens a small sheet, not an alert with a text field.
- **A change to a table's definition waits for Save** in the tab's `PendingChangesBar`.
- **Use macOS text styles**, not point sizes, and color only where it means something.
- **Sizes and contrast**: text is 13 pt and never under 10, a control is at least 20 by 20 pt, and text has a contrast of 4.5:1 in light and dark (3:1 from 18 pt or in bold). For touch, a custom control takes taps in 36 pt without looking bigger.
- **Nothing is told by color alone.** Add a shape, an icon or a word.
- **Animate through `withMotion` or `.motionAnimation`**, which respect Reduce Motion.

Use these before you build your own:

| Need | Use |
| --- | --- |
| An empty, failed or unavailable state, with its next step | `UnavailableStateView`, `StatePane` |
| A popover that edits a value | `PopoverEditorShell` |
| A column type field | `TypeField` |
| Read-only code | `CodeViewer` |
| A window beside the connection window | `SecondaryWindowShell` |
| A message about something on screen | `NoticeBar` |
| An alert | `AlertHelper`, or `.messageAlert` and `.errorAlert` in SwiftUI |

## Menus

- The menu bar always lists the same commands and dims the ones that can't run. A context menu leaves those out, except Cut, Copy and Paste.
- Every command in a context menu, on a hover button or on a swipe can also be reached from the menu bar or the window.
- A command keeps one name everywhere, in title case, starting with a verb. It ends with an ellipsis when it needs more input.
- Every toolbar command is in the menu bar too.

## Messages

- Show a message next to what it's about. Use an alert for a failed command or a decision that can't be undone, never just to inform and never at launch.
- A failure title reads "Couldn't Save “orders”". A confirmation reads "Delete “orders”?". Put names in curly quotes, and don't explain the buttons.
- Return confirms something the person chose. When they'd lose something they didn't choose to lose, the button is red and there's no default. Cancel is never the default.
- An error says what happened and what to do next. An empty state never stands in for an error, a cancelled load or a filter that matches nothing.
- Say what's loading, not only "Loading…". A spinner doesn't turn into a bar halfway.

## Where we differ from Apple's guidelines

The maintainer chose these. Don't "fix" them.

- The app has its own appearance setting and themes.
- The grid has its own find bar, because the system's can't pick a column, use a pattern or search rows that aren't loaded.
- A single result shows no tab row, to leave more height for the grid.
- The setup guide's page about usage data has **Share** selected.

## Older macOS

An older macOS gets the same functions in that version's own look, shapes and sizes included. Don't draw a newer macOS's design on it: the editor tabs are a capsule with glass from macOS 26 and a flat bar before it (`EditorTabStripStyle`). Put the `#available` check and its fallback in one shared helper, as `UnavailableStateView` does, not in each view. A macOS 27 API also needs `#if SDK_MACOS_27`.

## Lifecycle

- **`onDisappear` runs every time someone switches connection**, because the pane is taken out of the window, not destroyed. Release only what `onAppear` sets up again. Real cleanup goes in `dismantleNSViewController` or `ConnectionWorkspace.teardown()`.
- **Coming back runs `onAppear` and every `.task` again**, while `@State` survives. Loads started there have to skip what's already loaded, and count as done only once they finish.
- **Work that must outlive the pane** belongs to the coordinator.
- **A popover that edits data keeps its own copy** in `@State` and reports changes through a callback. Its content doesn't refresh when the view behind it does.
- **Write two linked fields as one value.** The second of two `Binding` writes undoes the first.
- **`.accessibilityIdentifier` on a container replaces the identifiers inside it.** Add `.accessibilityElement(children: .contain)` first.
- **A view that's AppKit on purpose says why in its type comment.** Read it before you convert one.

## The Connections list

- Build the outline from storage. Change storage (`ConnectionStorage.mutateConnections`, `GroupStorage.mutateGroup`), then call `rebuildOutline()`. Saving a record the view model holds overwrites changes made elsewhere.
- A row is its section plus its id (`LibraryRowID`), so a favorite can appear twice.
- A reload waits while someone drags or renames.

## Before you open the pull request

Look at the real window in light and dark, with a theme on and off, in an inactive window, and with Reduce Transparency and Increase Contrast. Check that VoiceOver reads every control, and that Return and Escape do what the buttons say.
