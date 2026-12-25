# 0054: Export results offers CSV options

- **Status**: Accepted; amends 0007 and 0043
- **Date**: 2026-12-16

## Context

Export results wrote CSV with the core's defaults, since the FFI's `export_rows` and `export_table` took no options ([0007](0007-browsing-a-connection.md)). The core's `CsvEncoder` already takes every option the Linux app offers: NULL as empty, line breaks as spaces, a header row, formula prefixing, delimiter, quoting, line ending and decimal separator. Windows could not reach them.

## Decision

`export_rows` and `export_table` take an optional `CsvExportOptions` after the format. Its fields and enums mirror the core's `CsvOptions`, with `CsvExportOptions.Default` delegating to the core's defaults. C# callers pass `null` for every other format.

The export dialog shows a CSV options group only while CSV is the chosen format, with the four on/off options, four combo boxes and Reset to defaults that Linux shows. The four are check boxes, as in Dump and Import, since they apply when Export is pressed. It starts from `Workbench.Settings` and saves each change to `settings.json`, as Linux saves each to GSettings, so the next export starts as the last ended.

The seven options that shape data (`csvDelimiter`, `csvQuote`, `csvLineBreak`, `csvDecimal`, `csvNullToEmpty`, `csvLineBreakToSpace`, `csvHeaderRow`) sync in a new `export` category. `csvSanitizeFormulas` stays on this PC, since an importer reads its prefix as part of the value (core ADR 0091). This amends 0007's consequence that there are no CSV options and 0043's category count.

## Rationale

- The core owns the encoders, so the dialog only picks values the core already honors; no writer changes.
- Mirroring Linux's labels and order keeps the two apps the same to use and to document.
- A category by option fits independent export preferences and keeps a rejected pull from discarding the rest.

## Consequences

- CSV exports can be shaped for a locale or a stricter spreadsheet without editing settings files.
- Other formats ignore the options; their export calls pass `null`.
- The formula prefix does not follow the user to another PC.
