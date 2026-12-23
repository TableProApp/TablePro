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

# Connection windows

- **What a window shows comes from its own `ConnectionWindowPhase`**, not from whether a session exists. `transition(to:for:)` is the only thing that changes it. A failed connect shows in the window, not in an alert.
- **Cancel updates the window at once.** The driver can still finish later, so check the workspace's `attemptToken` before you use the result.
- **A driver that's there isn't a live connection.** Read `reportedStatus`, not `status` or `hasDriver`, and change it only through `markSessionUnreachable` and `markSessionLive`. Don't set the driver to nil after an outage: the reconnect uses it.
- **Only the person closing tabs clears a connection's saved tabs.** A lost session also empties the tab list, so a save on teardown skips an empty one, and nothing clears the tabs before they've been restored (`hasObservedTabs`).
- **A restore merges into the tabs already there** (`RestoredTabMerge`). A link can open one first.
- **Opening a table never replaces a tab with unsaved edits, filters or sorting.** It opens a new tab.
- **Move a tab between connections only through `WindowManager.moveQueryTab`.** The tab stays where it is until the other connection can save it.
- **Reopen Last Session brings back every connection**, but only connected and failed ones connect again.
- **Titles come from `WindowTitleResolver` and `EditorTabLabelResolver`.** Don't set `window.title`. A title has to be right from the start, because AppKit draws background tabs that never become active.
- **A connection window never uses native tabs.** Set `tabbingMode = .disallowed` before it first shows. Data file windows do use them.
- **The connection rail shows from the second entry on**, and only while Show Connections is on. `WorkspaceRailStore.resolveEntries` sets the order for the rail and for the next and previous commands.
- **Command-W closes the front editor tab first**, through `EditorWindow.performClose(_:)`.
