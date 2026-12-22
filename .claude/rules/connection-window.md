---
paths:
  - "apple/TablePro/Core/Windows/**/*"
  - "apple/TablePro/Core/App/**/*"
  - "apple/TablePro/Core/Prompts/**/*"
  - "apple/TablePro/Core/Links/**/*"
  - "apple/TablePro/Models/Connection/**/*"
  - "apple/TablePro/Core/Database/Session/DatabaseManager*.swift"
  - "apple/Packages/TableProCore/Sources/TableProDatabase/**/*"
  - "apple/TablePro/Views/Main/**/*"
---

# Connection windows and sessions

- **A workspace's content comes from its own `ConnectionWindowPhase`**, never from `activeSessions` membership, which cannot tell connecting from failed from canceled. `ConnectionWindowPhaseMachine` owns the transitions (every phase has an exit), `ConnectionWindowPaneResolver` picks the pane, and a connect failure shows inline in `ConnectionUnavailableView`, never as an alert.
- **A cancel updates the UI at once and is fenced by the workspace's `attemptToken`**, because the driver may finish late. Closing a window cancels the attempt of every workspace it hosts.
- **`transition(to:for:)` is the only phase writer and ends in `syncPanes(of:)`** for the workspace it names, selected or not, so a background connection repaints. Panes rebuild only when their `WorkspacePaneRenderKey` changes, so a repaint request is cheap.
- **An installed driver is a handle, not a live connection.** Health comes from `ConnectionSession.liveness`, set only through `markSessionUnreachable(_:startedWith:info:)` and `markSessionLive`, and every UI reads `reportedStatus`, never `status` or `hasDriver`. Never nil the driver to signal an outage: metadata reads, queries and the reconnect still go through it.
- **"Reopen Last Session" brings back every connection on the strip, and only a connected or failed one dials again** (`retainsRestoreIntent`). A canceled or disconnected one comes back Not Connected.
- **Window titles go through `WindowTitleResolver`** and editor tab labels through `EditorTabLabelResolver`. Never write `window.title`; change `tab.title` and call `QueryTabManager.markTabRenamed(_:)`. A title must be right and non-blank from creation, because AppKit draws background tabs that never activate.
- **Only the user emptying a connection may clear its saved tabs**: `closeTabsByUser`, or `takeTabForMove` taking its last tab. A lost session empties the tab manager without the user closing anything, so teardown saves (`saveAggregatedSync`) skip an empty list, and a clear before the connection's saved tabs were read (`hasObservedTabs`) is refused.
- **A restore merges, never replaces.** A tab can reach a coordinator before its `.task` restore (a reopened or linked tab), so `RestoredTabMerge` keeps it.
- **A tab moves between connections only through `WindowManager.moveQueryTab`.** It stays in its source until the target workspace is `.connected` and its coordinator has settled its restore and can save (`hasObservedTabs`), so the target writes it at once; a queued move is dropped when the target turns `.unavailable`.
- **`openTableTab` never replaces a tab with unsaved edits, filters or sorting**; it opens a new editor tab instead.
- **A connection window never tabs.** `TabWindowController.makeEditorWindow` sets `tabbingMode = .disallowed` before the window first shows and nothing flips it: the rail switches connections and the editor strip switches tabs. Data file windows keep their own `tabbingIdentifier`, so `allowsAutomaticWindowTabbing` and the Window menu's window-tab items stay for them.
- **The rail shows from a second entry while the Show Connections setting is on**, never with one and never in a closing window (`ConnectionWindowPaneResolver.showsWorkspaceRail`). A connection going down does not bring a hidden rail back.
- **The rail's order is grouped by connection in `WorkspaceRailStore.resolveEntries`**, so its rows, the previous and next commands and a reorder walk one order. `WorkspaceRailGrouping` turns it into rows: a connection row with entry rows only from a second entry when the rail is wide, one tile per entry when it is narrower than `WorkspaceRailMetrics.Layout.listWidth`.
- **Cmd+W** reaches `EditorWindow.performClose(_:)`, which closes the frontmost editor tab before the window.
