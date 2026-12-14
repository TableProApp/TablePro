# 0048: Terminal tabs

- **Status**: Accepted
- **Date**: 2026-12-14

## Context

The core runs a terminal on libghostty-vt with ConPTY on Windows (core 0132), opens a session's own client from the session it holds (core 0133) and gives each view one frame at a time through a C ABI, with a text model for screen readers and the links of each cell. The macOS and Linux apps draw it themselves. The Windows app had no terminal.

## Decision

- **Off until turned on.** Settings > Terminal > Terminal tabs, off by default and kept on this PC only, since each PC has its own shell and clients (`AppSettings.TerminalEnabled`, in no sync category). Off, the app shows no menu item, takes no key, opens no client and makes no credential folder; turning it off closes every terminal tab.
- **Where.** File > New terminal tab and Ctrl+\` open the account's shell in the front connection's workspace. Database > Open in psql (or mysql, mariadb, sqlite3, redis-cli, never translated) opens the connection's own client and shows only when the core offers one (`DatabaseSession.TerminalClient`). A terminal tab is `TabKind.Terminal`: never written to `session.json`, never kept for Reopen closed tab, not restored by a reconnect, and no link or MCP tool reaches it. A tab moved to another window keeps its program.
- **Ctrl+\`.** WinUI takes no accelerator on the backquote key, so the window's root takes Ctrl with scan code 0x29, the same key on every layout, from any control. It is a fixed key no preset or user key takes.
- **Opening a client.** Each check that costs nothing comes first, every one before the keyring (core 0133): the offer, Safe Mode's refusal at Read-Only, the route, the tool on this PC (`TerminalClients.LocateAsync`, PATH then the installers' folders), then one question per open at Confirm writes. A refusal shows in a ContentDialog that names the client and the TLS mode where there is one, and opens no tab. The tab's `CancellationToken` goes in as the core's cancel; a terminal that still comes back after the tab closed is closed at once. A client's login files sit in `<data folder>\terminal-credentials`, LocalState's real path when packaged, swept at launch when the folder exists.
- **Health.** A shell lives with its window. A client holds its connection's session, ends when the connection goes Offline or Failed, waits through Reconnecting, and its Reopen waits until the connection is Online again (`TerminalLife`).
- **State.** An InfoBar over the last screen says the program exited (with its code), the connection was lost, or it could not open, with Reopen. The tab's title is the program's OSC title, else "Terminal" or the client's name.
- **Drawing** (core render.md 4.2). `TerminalControl` in `src/TablePro.Terminal` draws with Direct2D into a SwapChainPanel on the editor's per-thread device, one `tablepro_terminal_view_fetch` per Redraw, paced by the swap chain's frame latency waitable. Cells are whole device pixels. A run of single-width ASCII cells in one style is one DirectWrite layout whose characters advance exactly one cell; every other character gets a cached layout of its own on its cells, centred, or squeezed into them when wider, and box, block and powerline glyphs are stretched to fill their cell. The colors are the SQL editor's scheme for the appearance, else the Windows theme's, and the system's in high contrast; the 16 ANSI colors turn darker on a light background. A hidden tab gives its swap chain back.
- **Keys.** A key goes to the program by its scan code (GhosttyKey), with its Win32 record. A key that makes text waits for CharacterReceived, so a dead key's and AltGr's character is the one Windows made; text no key made, as the touch keyboard's, goes as text; a control character from CharacterReceived is dropped. Input methods compose through TSF (`TsfInput`, now in `TablePro.Graphics/Input`, shared with the SQL editor), drawn at the cursor. The app keeps only keys a terminal program has no use for: Ctrl+C with a selection (copy), Ctrl+Shift+C, V, A and F, Ctrl+V, Shift+Insert, Ctrl+Insert, Shift+PageUp, PageDown, Home and End and Ctrl+Shift+Up and Down to scroll, Ctrl+Tab, Ctrl+Shift+Tab, Ctrl+F4, Ctrl+1 to 9, Ctrl+\`, Alt+F4, the other Ctrl+Shift chords, and Shift+F10 and the menu key, which open the context menu. Ctrl+C without a selection, Ctrl+W, T, F, R, L, N, O, K, P, B, F5, F10 and Alt+letter reach the program. Edit's items name the terminal's keys while it is in front.
- **Mouse.** A program that tracks the mouse gets it, wheel included, unless Shift is held. Otherwise a drag selects, Alt makes it a rectangle, a double click selects a word and a triple click a line, and the wheel scrolls the history. Ctrl+click opens an http, https or mailto link; any other scheme can only be copied. The context menu offers Open link and Copy link on a link, Copy, Paste, Select all, Find and Clear.
- **Paste.** The core's safety rule decides; text it calls unsafe, a line break for a program without bracketed paste or the bracket's own end, waits for a ContentDialog that shows it.
- **Find.** A bar over the terminal searches the whole scrollback through the core, counts the matches, and Enter steps into older output, Shift+Enter back down.
- **Screen readers** (core render.md 4.4). The control is a Text control with the Text and Text2 patterns over the view's text model in UTF-16, the screen it drew and no more, LiveSetting Polite, and each frame's new lines raised as a notification (`TerminalTextOutput`). History is read by scrolling it into view.
- **ConPTY.** `Microsoft.Windows.Console.ConPTY` 1.25.261109001 ships `conpty.dll` beside the core and `<arch>\OpenConsole.exe` beside it, copied from the package by `TablePro.Interop` for a Windows runtime; the core loads them by absolute path from its own module's folder, so a test host that is not the app finds them too. Flags stay 0. The bundled host keeps its own copy of the screen, so a clear reaches it through `ConptyClearPseudoConsole` (core 0133, Clear).
- **Build.** The interop library builds the core with `--features terminal`; `-p:CoreTerminal=false` builds it without, where every terminal call answers `terminal.unavailable`. libghostty-vt is linked into `tablepro_ffi.dll`, never a DLL of its own. CI builds it once per target through `setup-ghostty-vt`; a release builds it from the checked tarballs. Their notices and ConPTY's ship in `Licenses\`.

## Rationale

- The module rule of the research report: a terminal is used weekly by some and never by most, so it is off until wanted, and leaves nothing behind while off.
- WinUI has no terminal control, and a web view or a console window is not native, so the control is the app's own over the same Direct2D, DirectWrite, TSF and UIA stack the SQL editor proved (0002).
- Scan codes keep a program's keys where the keyboard has them on every layout, as Windows Terminal reads them; waiting for the character keeps dead keys and AltGr right without reading the keyboard's state twice.
- The app keeps Ctrl+C only with a selection and Ctrl+V for paste, as Windows Terminal does, so Ctrl+C interrupts and Ctrl+W, T and F reach the shell.

## Consequences

- No shaping across cells: a ligature never forms, and a character a font draws from several cells is drawn in one.
- The text model is the viewport only, as on macOS and Linux, so Narrator users scroll to read history.
- Ctrl+\` cannot be rebound.
- By hand, on a real machine and not yet run: Telex, Pinyin, Japanese, Korean, dead keys and emoji input, and Narrator's reading of output and history.
