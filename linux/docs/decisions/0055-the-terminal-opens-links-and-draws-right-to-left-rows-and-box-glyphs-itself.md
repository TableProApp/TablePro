# 0055: The terminal opens links, and draws right-to-left rows and box glyphs itself

- **Status**: Accepted; amends 0052
- **Date**: 2026-12-14

## Context

0052 left four things to a later change: OSC 8 links, right-to-left rows in visual order, box and block glyphs drawn as paths, and the Ctrl+` row of Keyboard Shortcuts while the module is off. The core's frames carry each cell's link id and the URIs since core ADR 0133. The connection tree's menu had no way to open a session's client, and no shortcut preset could move New Terminal Tab.

## Decision

- **Links.** A link is read from the frame the view last drew, at the pointer's own position; the tooltip shows the link found there, not the one under GTK's whole-pixel tooltip point. Ctrl alone and a primary click open it, before the program's mouse mode sees the click; the pointer turns to a hand while Ctrl alone is held over one; the link under the pointer is underlined; a tooltip shows its address with control and direction characters escaped and the text cut at 300 characters. The context menu opened on a link leads with Open Link and Copy Link. Only http and https links with a host open, through `gtk::UriLauncher`, by the rule the assistant's links already followed (`ui::web_link`); any other link is copied, never opened, and Ctrl+click on one rings the bell, as a desktop that fails to open a web link does.
- **Right to left.** A row of the primary screen that holds a strong right-to-left character, an Arabic number or an explicit embedding is itemized by Pango with a left-to-right base, which gives each cell its embedding level, and reordered cell by cell by Unicode's rule L2, which gives each logical cell its drawn column. `pango_reorder_items` does the same over items, but its binding frees the items twice. A cell in a right-to-left run is shaped with a right-to-left base, so a bracket mirrors; every other cell is shaped with a left-to-right base whatever the desktop's direction. Selection, search matches, the cursor, the preedit, mouse hits, link hits and accessible extents go through the same map; the accessible text stays in logical order. The alternate screen stays in logical order.
- **Joining.** Cells are shaped one at a time, so Arabic letters keep their isolated forms.
- **Box glyphs.** U+2500 to U+259F and the powerline arrows U+E0B0 to U+E0B3 are drawn as rectangles in whole device pixels, each stroke at least one, and GSK paths clipped to their cell, the same shapes as the macOS view. `scripts/ghostty-vt/generate-tables.py` writes both apps' box tables from libghostty-vt's `box.zig`.
- **Open in from the tree.** An open session's row in the connection tree offers Open in <client> through `win.open-cli-in`, whose target names the row's session and the client the item shows, and that client alone opens. The item is read when the menu opens, and shows only while the session is online, which a client's launch needs, and where the session's main-menu item would be enabled.
- **Keys.** The core's keymap action `newTerminalTab` moves `win.new-terminal` under a preset that has a key for it. Keyboard Shortcuts lists New Terminal Tab only while the module is on.
- **Accessibility test.** A widget test calls every `GtkAccessibleText` method through GTK's interface table on a live terminal. CI's GTK test suite runs GTK's test accessibility backend with no AT-SPI bus, so no test drives the widget through AT-SPI itself.

## Rationale

- Ctrl+click opens a link in the terminals Linux users already know; a plain click must keep selecting text.
- A program can print any text over a link, so its address is shown before a click, and a scheme that names a file or another app is never handed to the desktop from text the app did not write.
- A terminal's paragraph direction is left to right, and full-screen programs place every cell of the alternate screen themselves, as ECMA TR/53's implicit mode leaves them to.
- No font draws box lines that meet at every size and scale; paths on whole device pixels do.

## Consequences

- Arabic text reads in the right order but without its joined forms.
- Box strokes are whole device pixels from the grid's origin, which is where GTK places the view plus its six-pixel padding; at a fractional scale that origin can fall between device pixels, where the renderer smooths a stroke's edges. No stroke, dash or block is lost at any scale: each keeps at least one device pixel on the side of the cell it belongs to, so in a cell only a few pixels wide an eighth block or a dash is that pixel, not its exact fraction.
- An input method's preedit is drawn left to right from the cursor's drawn cell, over the cells beside it, on a reordered row too.
- A selection holds logical cells, as the copied text does: on a reordered row its highlight marks those cells where they are drawn, so an Alt rectangle dragged across such a row selects the same logical columns as on every other row and need not look rectangular there.
- A program that tracks the mouse never sees a Ctrl+click on a link.
- A right-to-left row's mouse reports name the logical column under the pointer; a point outside the grid is reported as it is, on any row. The encoder's surface and padding stay what the view gives it, as before this change, so at a fractional scale a point within a device pixel of a cell's edge can report the cell beside it, on any row.
- The hand pointer follows Ctrl as GTK reports the modifiers to the terminal's key controller and to pointer motion; with the keyboard elsewhere, or a modifier change GTK reports late, it changes at the next of those events. A click always reads the modifiers it was made with.
- 0052's Consequences about logical rows, box glyphs from the font, links and the Ctrl+` row no longer hold.

## Alternatives considered

- **Opening any scheme the desktop handles.** A program's link could start an app or open a local file the user did not mean to.
- **Shaping whole right-to-left runs.** It would join Arabic letters, but a joined glyph spans cells the grid places one by one; that needs a per-cluster cell map from the shaper and is left for later.
- **An AT-SPI client in CI.** It needs a second test process on the atspi backend, an AT-SPI bus and a client library the CI container lacks.
