# 0052: The terminal is a widget of our own on libghostty-vt

- **Status**: Accepted
- **Date**: 2026-12-14

## Context

Principle 2 asks for the widget GTK and libadwaita provide before anything drawn by hand. GNOME's terminal widget is VTE, which brings its own parser and screen model; the core's terminal runs on libghostty-vt for every app ([core 0132](../../../core/docs/decisions/0132-the-core-s-terminal-runs-on-libghostty-vt-built-from-source.md)). VTE is in none of the GNOME 49, 50 or 51 Flatpak runtimes.

The research probe (P2) put VTE 0.84 and a widget of our own on libghostty-vt side by side under IBus and Orca. They matched on Telex, Anthy, dead keys and compose, on AT-SPI's role, text, caret and text-changed events, and on what Orca spoke. Frame cost tied at 60 fps. Two gtk4-rs 0.11.5 crashes showed up first: an empty default attribute list, and any `AccessibleTextImpl` method left to its default.

## Decision

- **`ui::terminal::view::TerminalView`**, a `gtk::Widget` with `AccessibleRole::Terminal` that implements `gtk::Scrollable` inside a `gtk::ScrolledWindow`. The frame's scrollbar drives the vertical adjustment and the adjustment scrolls the session.
- **Drawing.** Each frame the session wakes it for is fetched once per frame clock tick. A row is a cached render node per (screen, row id), rebuilt when the frame marks it dirty: backgrounds, then glyphs shaped by Pango per cell and placed on the grid, one `gsk::TextNode` per font and color, then decorations. Cells are whole device pixels. Selection, search matches and the cursor are drawn over the rows.
- **Input.** An `EventControllerKey` with a `gtk::IMMulticontext` (purpose Terminal, cursor location at the cursor cell). A commit is sent as text; any other key becomes a core `KeyEvent` from its XKB keycode, its modifiers with the right-hand ones tracked from their own presses, and its unshifted character. The preedit is drawn on the grid, a wide character over two cells.
- **Keys.** The terminal takes every key that reaches it, Tab included. Ctrl+Shift+C, V, F and A, Shift+Insert, Menu and Shift+F10 stay the app's. Application accelerators run before the focused widget, so while a terminal has focus in the active window, `application::key_yield` takes each bare Ctrl plus letter off the `win.*` actions' accelerators, and puts them back when the terminal loses focus or the window stops being active. The actions stay enabled, so their menu items still work. `app.*` actions and the tab view's keys stay the app's.
- **Mouse.** One, two and three clicks select a cell, a word and a line; a drag selects, a rectangle with Alt; Shift selects while a program tracks the mouse. The selection goes to PRIMARY, and a middle click pastes it.
- **Accessibility.** Every `AccessibleTextImpl` method is implemented, and the default attributes always name the font. The text is the viewport, as `a11y::TextModel::from_frame` builds it from each frame drawn; `TextModel::diff` gives one Remove while the old model is in place, then the Insert, then the caret, in scalars. Output is not announced separately: Orca reads the inserts.
- **The tab.** A `gtk::Stack` holds the view under a `gtk::SearchBar` and an `adw::Banner`, and an `adw::StatusPage`. An exit or a lost connection keeps the last screen readable under the banner, with Reopen; a refusal, which ran nothing, shows the page. Colors come from the editor's GtkSourceView scheme and the GNOME palette, the font from the editor font.
- **The module.** GSettings `terminal-enabled`, off by default, with its switch in Preferences > General. Off leaves no action, menu item or key behind, and turning it off closes every terminal tab. The Cargo feature `terminal` and the Meson option `terminal` build it at all.

## Rationale

- One VT engine across Linux, Windows and macOS keeps escape sequences, keyboard protocols and scrollback the same on every platform.
- The probe showed the widget at VTE's level on input methods and screen readers, which is what principle 2 protects.
- Moving the accelerator, not the action's enabled state, leaves every binding that enables an action in charge of it; a shortcut controller on the terminal runs too late.

## Consequences

- The widget carries work VTE gives for free: right-to-left rows drawn in visual order, box and block glyphs drawn as paths, hyperlinks and blinking. Rows are drawn in logical order and box glyphs come from the font until then.
- The Ctrl+` accelerator is listed in Keyboard Shortcuts while the module is off, where it does nothing.
- Text an input method commits goes to the program as text, as GNOME's terminal widget sends it, so a program in the kitty keyboard protocol's report-all-keys mode gets plain text for printable keys; other keys go through the core's encoder in every mode.
- Closing a terminal tab, its workspace or the window ends its program without asking, as closing a terminal does; a client's uncommitted transaction rolls back as when its connection drops. The tab cannot tell a shell at its prompt from one running a job, which only a foreground-process check could, and the Flatpak cannot see the host's.
- Quitting does not wait for a terminal's close grace: the process's end closes each master, which hangs its programs up as the kernel does. A program that ignores the hangup keeps running, and a client's credential folder goes at the next sweep, when the module turns on or the next client starts.

## Alternatives considered

- **VTE.** A second parser and screen model on Linux alone, three more Flatpak modules, and `vte-2.91-gtk4 >= 0.84` for the packages.
- **A shortcut controller on the terminal in the capture phase.** Application accelerators still run first.
