# 0053: Export results offers JSON Lines

- **Status**: Accepted; amends 0007
- **Date**: 2026-12-16

## Context

Export results writes CSV, JSON, Excel, Markdown, HTML, XML or SQL INSERT ([0007](0007-browsing-a-connection.md)), and the core already has a JSON Lines encoder for Copy as. A tool that reads a file a line at a time wants one JSON object per line with no array around it, which a JSON file does not give it. The FFI's `ExportFormatTag` named no JSON Lines format, so Windows could not ask the core for it.

## Decision

`ExportFormatTag::JsonLines` writes a result or a table through `JsonLinesEncoder`, one object per row with a line break after each. Windows offers JSON Lines after JSON under the label JSON Lines with the `.jsonl` extension. It exports the rows a query result holds, or a table's current page or the whole table under its filter and sort, as every other format does. A JSON column's document keeps its tokens and has raw line breaks written as spaces, so each row stays on one line.

## Rationale

- The core's encoder and export job already stream a row at a time with progress, cancel and a file that appears whole, so the format needs one enum arm and no new writer.
- JSON Lines puts one row on every line by design, so it is a choice of its own rather than an option on JSON.

## Consequences

- JSON Lines shares the export dialog's format list, progress bar, cancel and Safe Mode behavior with every other format.
- Copy as JSON Lines and the file export share one encoder, so both write the same objects.
