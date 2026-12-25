---
paths:
  - "apple/TableProUITests/**/*"
  - "apple/TestPlans/UI.xctestplan"
---

# UI tests

Add one only for a whole user flow that behaves the same every time. Test everything else as a unit test. The plan has to finish within 17 minutes on CI.

## Setup

- Every suite subclasses `UITestCase`, which gives each test its own data folder. `launchWithFixture` opens a small SQLite database, and there are launchers for a table, a data file, a shared connection and a link.
- Set a preference with a launch argument, not an environment variable.
- The plan runs a failed test once more. A test that passes only the second time is flaky: fix it, or open an issue.

## Finding and clicking

- Use `typeShortcut(_:)` for a command with a shortcut, and `menuItem(_:under:in:)` for one without. A menu click can stall, and on CI's 1024 by 768 screen a long menu scrolls and the click lands on another item.
- Search inside the window or sheet that has the element. Searching the whole app can take minutes next to a full grid.
- Wait with `waitToExist` or `UITestPoll.until`. Use `waitUntilHittable` before you click in something that slides open.
- A right-click menu item is `contextMenuItem(_:in:)`. A link-styled button isn't in `buttons`, and a Settings toggle is a switch.
- Type in the SQL editor with `typeQuery(_:in:)`, which waits until the editor takes the keys.
- Check focus with `holdsKeyboardFocus(_:)`. `hasFocus` crashes.
- Scroll over the content, not the window. A made-up scroll isn't a trackpad, so check that your test fails on the old code.
- Switch result views from the menu (`showResultView(_:in:)`). The sidebar can cover the status bar on CI.

## The grid

- Read and click through `FixtureGrid`, or `gridPoint(in:of:dy:)`. Don't call `click()` on a row or a cell: it can land on the window's close button.
- Call `waitForClickableRows(in:)` first. The grid appears before its rows.
- Take `dy` from a row's frame. A small fixed number hits the header.
- Rows and columns count from 1. The column is its position on screen, so moving or hiding one changes the numbers after it.
- A cell off screen doesn't exist yet. Scroll to its column first.
- `FixtureFile` reads and writes the database directly, to set up or check data.

## On a developer's Mac

- UI tests need Automation Mode, which only the user can turn on. They also can't start while TablePro is open. Don't quit the user's app: let CI run them.
- Don't pass `CODE_SIGNING_ALLOWED=NO` for a local UI run. macOS kills the unsigned runner.
- When one fails, open its `element-tree-<n>` attachment first.
