# 0162: CSV import keeps missing fields apart from empty ones

- **Status**: Accepted. Amends the CSV padding rule in [0030](0030-storage-import-and-library-through-the-ffi.md).
- **Date**: 2026-12-29

## Context

With the header `name,city`, the row `Ada` leaves the city to the database. The row `Ada,` supplies an empty field. Padding the first row turned it into the second before `row_to_cells` could tell them apart.

## Decision

Keep each record at its original length in the preview and the write. The widest record still sets the range of field numbers that a mapping can use.

## Consequences

- The preview samples only fields present in the file.
- A missing field takes the same path as a skipped column. An explicit empty field still follows the column type and the chosen NULL text.
- On Linux, one wide record no longer adds empty strings to every other row. Windows no longer pads one row at a time.
