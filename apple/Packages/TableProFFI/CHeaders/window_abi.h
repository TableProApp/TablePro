// The window cursor ABI of core/crates/ffi/src/window_abi.rs, for the Swift TableProFFIC module. UniFFI generates the
// rest of that module; these raw extern "C" functions are not UniFFI, so they are declared here by hand and pinned to
// the Rust structs by the layout test in window_abi.rs. Windows reads the same ABI through csbindgen (ResultCursor.cs).
// build-core.sh copies this into the generated include directory and adds it to the module map.
#pragma once

#include <stdint.h>

// One window of a result set, valid until the cursor's next fetch or its free. Cells are column by column: the cell of
// row r and column c is (c - first_column) * row_count + (r - first_row). A cell's text is
// text[offsets[cell] .. offsets[cell + 1]], UTF-8. nulls and truncated hold one bit per cell, lowest bit first.
// column_kinds and cell_kinds hold a ValueKind byte each; a cell's kind says what its raw holds.
typedef struct TpWindow {
    uint64_t first_row;
    uint64_t total_rows;
    uint32_t row_count;
    uint32_t first_column;
    uint32_t column_count;
    uint32_t finished;
    const uint8_t *column_kinds;
    const uint8_t *cell_kinds;
    const uint8_t *nulls;
    const uint8_t *truncated;
    const int64_t *raw;
    const uint32_t *offsets;
    const uint8_t *text;
} TpWindow;

// A cursor over one result set, opened by ResultSet.openCursor(). One thread reads it at a time.
typedef struct TpCursor TpCursor;

// Packs the rows from first_row and the columns from first_column that the set holds, up to the counts asked for.
// Null when cursor is null or the window's text could pass 4 GiB.
const TpWindow *tablepro_cursor_fetch(TpCursor *cursor, uint64_t first_row, uint32_t row_count, uint32_t first_column,
                                      uint32_t column_count, uint32_t max_chars);

// As tablepro_cursor_fetch, with each line break in a cell kept as one '\n', for a grid that wraps its cells.
const TpWindow *tablepro_cursor_fetch_lines(TpCursor *cursor, uint64_t first_row, uint32_t row_count,
                                            uint32_t first_column, uint32_t column_count, uint32_t max_chars);

// Lays out the dates, timestamps and clocks of every later window as format says: 0 ISO, 1 ISO date, 2 US long,
// 3 US short, 4 EU long, 5 EU short; any other is ISO. A cursor starts at ISO.
void tablepro_cursor_set_date_format(TpCursor *cursor, uint32_t format);

// Frees a cursor ResultSet.openCursor() returned, once.
void tablepro_cursor_free(TpCursor *cursor);
