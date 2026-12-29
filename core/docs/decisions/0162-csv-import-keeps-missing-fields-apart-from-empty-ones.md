# 0162: CSV import keeps missing fields apart from empty ones

- **Status**: Accepted. Amends the CSV padding rule in [0030](0030-storage-import-and-library-through-the-ffi.md).
- **Date**: 2026-12-29

## Context

With the header `name,city`, the row `Ada` says nothing about the city and the row `Ada,` says it is empty. `row_to_cells` leaves a missing field to the column's default, but `read_csv` padded every short row to the widest first, and the FFI's import padded each one again, so a missing field was written as empty text or NULL.

## Decision

`read_csv` keeps each row as long as the file wrote it, for the preview and for the import, and `read_csv_records` is gone. `CsvSheet::width` gives the widest record, which sets the fields a mapping can name.

## Consequences

- A missing field is written as a skipped column is: the INSERT leaves the column out. A `NOT NULL` column without a default refuses the row, where it took empty text before.
- A field that is there but empty, quoted or not, still follows the column's type and the chosen NULL text.
- Rows of different lengths write different columns, so they go in separate statements.
- One wide record no longer adds empty strings to every other row, on Linux as on Windows.
- macOS and iOS import through a Swift plugin, which reads a missing field as an empty one. Their option to import empty fields as NULL decides both.
