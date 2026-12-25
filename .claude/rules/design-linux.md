---
paths:
  - "linux/crates/app/src/ui/**/*"
  - "linux/data/**/*"
---

# Views on Linux

Use the libadwaita widget, the way the [GNOME guidelines](https://developer.gnome.org/hig/) describe it. Follow GNOME where it differs from the Mac app, but keep the Mac's names for the same feature.

## Layout

- **The window works at 1024 by 600** with nothing cut off. Wide content has a maximum width.
- **A header bar is quiet**: few buttons, each with an icon and a tooltip, menus at the end. No button in it is only text, suggested or destructive.
- **The main menu ends with** Preferences, Keyboard Shortcuts, Help and About TablePro. It has no Quit.
- **A side pane** toggles with `F9`.
- **Colors and sizes come from the style classes** and variables. Don't fix a color or a font size.

## Controls

- **A setting is a switch row**, and its label is a noun. A drop-down has three options or more.
- **Every control works from the keyboard**, and every labeled one has an access key. A shortcut never uses `Alt` or `Super` alone.
- **Hovering, double-clicking and right-clicking are never the only way** to a command.
- **Buttons, menus, headings and switch labels use Header Capitalization.** Field and checkbox labels use sentence case.
- **A label ends with an ellipsis** when more input is needed.

## Messages

- **An event is a toast.** A lasting state, such as a lost connection or read-only, is a banner with at most one button.
- **A dialog answers something the person did**, and only when it can't be undone. If it can, do it and offer Undo in the toast.
- **Cancel comes first and `Escape` runs it.** The other button is a verb, such as Drop. `Return` runs it, unless it destroys something: then there's no default.
- **Dropping or truncating waits for Save**, as on the Mac.
- **Name the real cause and the setting that changes it.** A limit can come from Preferences, the connection or the server, so don't blame one of them without knowing.
- **A spinner** shows after about three seconds, next to what's loading. Past 30 seconds, show a bar with the count.
- **An empty view** is an `AdwStatusPage` with an icon, a title, one line of help and the button for the next step.

## Before you open the pull request

Look at it in light, dark and high contrast, with large text, and with the keyboard only. Check that a screen reader names every control.
