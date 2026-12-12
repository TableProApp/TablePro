# 0047: Grid display settings

- **Status**: Accepted
- **Date**: 2026-12-11

## Context

Settings > Data grid had the cell font, its size, the NULL text and wrapping. macOS also offers the row height, alternating row backgrounds and the date format, and the Linux app offers the same three. Every grid showed ISO dates, 32 px rows at 14 px and no stripes.

## Decision

- **Row height**: Compact, Normal, Comfortable or Spacious in a ComboBox, Normal by default. Normal is the 32 px row a 14 px font has had since the grid's gate (0003); each step is 4 px, as a macOS step is, so 28, 32, 36 and 40 px at 14 px and 100%. The font size and the text scale grow the row as they did; the header keeps the Normal height. The in-place editor keeps its text where the cell's is.
- **Alternate row backgrounds**: a ToggleSwitch, on by default as on macOS. The second row and every other after it take `SubtleFillColorSecondary` across its cells, frozen ones included; the row numbers keep the header color. The wash is translucent, so a selection and the find and rule washes show through. High contrast draws none, as it draws no rule color.
- **Date format**: ISO 8601, ISO date, US long, US short, EU long or EU short in a ComboBox, each with its sample as macOS words it, ISO by default. The core lays out a typed date, timestamp or clock in each window it packs (core 0128); text that looks like a date keeps its text. Find matches the text the grid shows and searches again when the format changes. A copy, an edit's starting text, the value viewer, the details pane and highlight rules keep ISO.
- All three apply at once to every open grid, a result's, a table's structure and a key's, through `DisplaySettings`, and sync in the `dataGrid` category as `gridRowHeight`, `gridDateFormat` and `gridAlternateRows` (core 0091), where the Mac's holds `rowHeight`, `dateFormat` and `showAlternateRows`.

## Rationale

- WinUI's own SettingsCard, ComboBox and ToggleSwitch. The grid draws its rows itself (0003), so it draws the stripe on the row's surface beneath the text.
- The Mac's heights are 20 to 32 px; keeping Normal at the gate's 32 px keeps every grid as tall as it was, and the 4 px step keeps the Mac's spacing.
- The core already lays out dates for Linux, so all three apps show one text for a value.

## Consequences

- A grid's cache reads with the grid's date format and line breaks wherever it is made again, after an edit or a column move.
- A share's preview keeps its own grid and shows the masked text it sends.
