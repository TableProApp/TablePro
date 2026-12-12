# 0128: A result window lays out dates in the format the grid picks

- **Status**: Accepted; amends 0003 and 0094
- **Date**: 2026-12-11

## Context

A grid on macOS and Linux shows dates, timestamps and clocks in the format Settings picks: ISO 8601, ISO date, US long or short, EU long or short. Linux lays them out with `tablepro_core::grid::date_display`, which keeps the declared precision, a BC era and the offset the core writes. A window from the FFI cursor (0003) carries only the ISO text, so the Windows app would have to parse that text back to lay it out, and find in the grid (0094) would match text the grid no longer shows.

## Decision

- **The cursor lays out the dates of every window it packs** in a `GridDateFormat` the app sets, through `tablepro_cursor_set_date_format(cursor, format)` in the C ABI of 0003. The number never changes for a format; an unknown one is ISO, and a new cursor starts at ISO. The layout is `date_display::formatted`, so every app shows the same text.
- **Only a typed date, timestamp or clock changes.** Its kind and `raw` stay as they were. Text that looks like a date, infinity and a value the driver could not read keep their own text.
- **`ResultSet::find` takes the format too**, so a match is the text the grid shows. A pending edit stays as typed.
- **Everything that reads a value back keeps ISO**: `cell_text` and the text head, a copy, an edit's starting text, the value viewer and highlight rules, as on Linux. Each parses or compares the core's canonical text.

## Consequences

- Windows reads its windows in the format Settings holds and searches again when it changes; macOS can take the same call when its grid reads windows from the core.
- A new layout is one more `DateFormat` in the core and one more number here, with no change to the window's buffers.

## Alternatives considered

- **Lay out the ISO text in each app.** It parses the core's text back and repeats `date_display` per language, which 0001 rules out.
- **Format from `raw`.** It loses the declared precision and a BC era, as 0003 measured for platform formatters.
