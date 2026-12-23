---
paths:
  - "windows/src/TablePro.App/**/*"
  - "windows/src/TablePro.App.Model/**/*"
  - "windows/src/TablePro.DataGrid/**/*"
  - "windows/src/TablePro.Editor/**/*"
  - "windows/src/TablePro.Terminal/**/*"
---

# Views on Windows

Use the WinUI control, the way the [Fluent guidance](https://learn.microsoft.com/windows/apps/design/) describes it. Follow Fluent where it differs from the Mac app, but keep the Mac's names for the same feature.

## Layout

- **Mica is the window's base**, and content sits on a layer above it. Acrylic is only for menus and flyouts.
- **Sizes and margins are multiples of 4.** Text is 12 px or more, semibold 14 or more.
- **Settings is split into pages** with their own list, in one column about 1000 px wide at most. A setting takes effect at once, and one that's off says why.
- **Colors come from theme resources**, never a fixed value, so the four contrast themes work.

## Controls

- **All text uses sentence case**, titles and buttons too.
- **A switch takes effect at once.** A choice that waits for a button is a check box. Up to eight exclusive options are radio buttons, more are a combo box.
- **A few fixed views of one place** are a `SelectorBar`. Tabs people open and close are a `TabView`.
- **`F6` and `Shift+F6` move between the panes.** WinUI doesn't do this for you.
- **Menus and main buttons have access keys**, and a shortcut shows in its menu item or tooltip.
- **Every command for an item is in its context menu.** One on a hover button also works by touch and keyboard.
- **Focus never starts on a button that can lose data.**

## Messages

- **A dialog is for something people must stop for**, one at a time per window. One more input or a detail is a flyout.
- **The action is on the left and the safe button on the right.** The action is a verb that answers the title, such as Drop, not OK.
- **A lasting state** is an `InfoBar`. A finished action isn't.
- **Dropping or truncating waits for Save**, for schemas and databases too, as on the Mac.
- **A wrong field is marked at the field**, and a required one has an asterisk. Require only what the server needs.
- **A `ProgressRing` means wait. A `ProgressBar` means carry on working.** Show the amount when it's known.
- **An error says what happened and what to do**, and doesn't blame the person.

## Before you open the pull request

Look at it in light, dark and a contrast theme, with text at 200 percent, and with the keyboard only. Check that Narrator names every control.
