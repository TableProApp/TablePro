---
paths:
  - "apple/TablePro/Views/DataGrid/**/*"
  - "apple/TablePro/Core/DataGrid/**/*"
  - "apple/TablePro/Views/Results/**/*"
  - "apple/TableProTests/Views/DataGrid/**/*"
  - "apple/TableProTests/Core/DataGrid/**/*"
  - "apple/TableProTests/Views/Results/**/*"
---

# Data grid

`DataGridModel` (`Core/DataGrid`) holds the state, the AppKit view (`Views/DataGrid`) draws it, and an adapter connects each owner. An owner talks to the model, never to the view.

## State

- **Use `RowID` and `DataGridColumnID`.** An `Int` is a display position and is only good inside one call, so take the ids before a popover, a sheet or an `await`.
- **The owner calls `reloadRows()` when rows were replaced**, or `apply(_:)` when some changed.
- **One gesture is one `model.commit(_:actionName:)`**, so it's one undo.
- **Change the selection through `GridSelectionReducer`.** Commands read `GridSelection.Mode` (a cursor, cells or rows), not the shape of the selection.
- **What a grid offers is in `configuration.commands`.**
- **Only a real table in the data tab saves its layout.** Every other grid is `.ephemeral`.
- **A tab hands its grid a `DataTabGridPresentation` named by the tab.** An `onChange` closure still sees the old tab during a switch, and would write into the wrong model.

## Drawing

- **Rows draw their own cells** through `DataGridCellRenderer`. A view per cell makes scrolling about 30 times slower. Only the cell being edited and the accessibility stand-ins have views.
- **A change redraws rows with `needsDisplay`.** Reloading a row ends its edit, and a full `reloadData()` drops the selection.
- **Don't hide off-screen columns with `isHidden`.** Each write costs as much as the number of columns.
- **Leave `gridStyleMask` empty** and draw the lines in `DataGridBodyChrome`. AppKit's vertical lines add a view per column.
- **Don't use the focus ring API for the active cell.** It draws wrong here. The colors come from `model.themeScope`.
- **Wrapped rows get their height from `display.lineCounts`.** When a count changes, call `noteHeightOfRows` on both panes. Don't reload.

## Frozen columns

- The frozen pane is a second table over the first. The main table keeps every column, the keyboard focus and VoiceOver. `gridHasFocus` tells both how to draw.
- Row height, row count, inserts and removals reach both panes in the same call.
- `DataGridContainerView.syncVertical` is the only place that lines the panes up. The frozen pane passes its wheel events to the main one.
- Look a column up with `DataGridPane.slot(atTableIndex:columns:)`, not a fixed index. The row numbers come first.
- A freeze rebuilds both column lists and sets width and position again. Removing and adding a column alone loses them.

## Keyboard and menus

- Handle responder actions, not key codes, and send what you don't handle to `super`.
- Compare modifiers within Command, Shift, Option and Control only. Forward Delete also carries `.function`.
- The context menu acts on the selection when the click is inside it, otherwise on the clicked cell, and never moves the selection.
- The sort lives in the model. Write `sortDescriptors` under `isApplyingSortDescriptors`, or the callback runs again.

## Accessibility

- AppKit finds cells only through views, so `DataGridAccessibilityCellView` stands in for the cells on screen while a reader is active. Check it whenever row drawing changes. Adding one for every row freezes the app.
- A cell reads "Row N, column M: value". N is the number in the gutter, which a filter doesn't change, and M is the display position. The UI tests find cells by it.
