// The terminal frame ABI of core/crates/ffi/src/terminal_abi.rs, for the Swift TableProFFIC module. These raw extern "C"
// functions are not UniFFI, so they are declared here by hand and pinned to the Rust structs by the layout test in
// terminal_abi.rs. Windows reads the same ABI through csbindgen. build-core.sh copies this into the generated include
// directory and adds it to the module map. A core built without its terminal feature answers null to every call.
#pragma once

#include <stdbool.h>
#include <stdint.h>

// Bits of TpTermFrame.cursor_flags. IN_VIEWPORT is clear when the viewport is scrolled away from the cursor.
// PENDING_WRAP is set when the program filled the row's last cell and the next character wraps to the next row first.
#define TP_TERM_CURSOR_VISIBLE (1u << 0)
#define TP_TERM_CURSOR_BLINKING (1u << 1)
#define TP_TERM_CURSOR_IN_VIEWPORT (1u << 2)
#define TP_TERM_CURSOR_PASSWORD_INPUT (1u << 3)
#define TP_TERM_CURSOR_PENDING_WRAP (1u << 4)

// Bits of TpTermRow.flags. A selected row has selection_start to selection_end, exclusive, selected. A wrapped row
// soft-wraps into the next.
#define TP_TERM_ROW_DIRTY (1u << 0)
#define TP_TERM_ROW_SELECTED (1u << 1)
#define TP_TERM_ROW_WRAPPED (1u << 2)

// Bits of TpTermCell.flags. Bits 8 to 10 hold the underline: 0 none, 1 single, 2 double, 3 curly, 4 dotted, 5 dashed.
#define TP_TERM_CELL_BOLD (1u << 0)
#define TP_TERM_CELL_ITALIC (1u << 1)
#define TP_TERM_CELL_FAINT (1u << 2)
#define TP_TERM_CELL_BLINK (1u << 3)
#define TP_TERM_CELL_INVERSE (1u << 4)
#define TP_TERM_CELL_INVISIBLE (1u << 5)
#define TP_TERM_CELL_STRIKETHROUGH (1u << 6)
#define TP_TERM_CELL_OVERLINE (1u << 7)
#define TP_TERM_CELL_UNDERLINE_SHIFT 8
#define TP_TERM_CELL_UNDERLINE_MASK (0x7u << 8)
#define TP_TERM_CELL_HYPERLINK (1u << 11)
#define TP_TERM_CELL_SEARCH_MATCH (1u << 12)
#define TP_TERM_CELL_SEARCH_CURRENT (1u << 13)

// One row of the viewport. An equal (frame screen, id) is the same row across fetches, whatever its y.
typedef struct TpTermRow {
    uint64_t id[2];
    uint32_t y;
    uint32_t flags;
    uint32_t selection_start;
    uint32_t selection_end;
} TpTermRow;

// One cell. Its UTF-8 is text[text_offset .. the next cell's text_offset, or text_len for the last]; blank and spacer
// cells hold none. Colors are 0xRRGGBBAA, already resolved; an underline_color with alpha 0 is the foreground. width is
// 0 for the spacer after a wide character, else 1 or 2.
typedef struct TpTermCell {
    uint32_t text_offset;
    uint32_t fg;
    uint32_t bg;
    uint32_t underline_color;
    uint16_t flags;
    uint8_t width;
    uint8_t reserved;
} TpTermCell;

// A rect of the text model in cells: column x and viewport row y, width and height in cells.
typedef struct TpTermCellRect {
    uint32_t x;
    uint32_t y;
    uint32_t width;
    uint32_t height;
} TpTermCellRect;

// The viewport, valid until the view's next fetch or its free. Cells are row major, rows * cols of them. A cursor_color
// with alpha 0 is the foreground; cursor_style is 0 block, 1 bar, 2 underline, 3 hollow block. screen is 0 for the
// primary screen and 1 for the alternate one. full_redraw is 1 when every row must be drawn, not only the dirty ones.
// links holds one OSC 8 link id per cell, row major, 0 for none, or is null with link_count 0 when no cell holds a link;
// otherwise link_count is cell_count, and a wide character's two cells share its id. Ids run from 1 to link_id_count,
// one per URI, and tablepro_terminal_view_link_uri names each.
typedef struct TpTermFrame {
    uint64_t generation;
    uint64_t scrollbar_total;
    uint64_t scrollbar_offset;
    uint64_t scrollbar_len;
    uint32_t foreground;
    uint32_t background;
    uint32_t screen;
    uint32_t cols;
    uint32_t rows;
    uint32_t cursor_x;
    uint32_t cursor_y;
    uint32_t cursor_color;
    uint32_t cursor_style;
    uint32_t cursor_flags;
    uint32_t full_redraw;
    uint32_t row_count;
    uint32_t cell_count;
    uint32_t text_len;
    const TpTermRow *row_data;
    const TpTermCell *cells;
    const uint8_t *text;
    const uint32_t *links;
    uint32_t link_count;
    uint32_t link_id_count;
} TpTermFrame;

// The one view of a session, opened by TerminalSession.openView(). One thread reads it at a time.
typedef struct TpTermView TpTermView;

// Packs the viewport. Null when view is null or the frame could not be read. The view keeps the last screen after the
// session closes.
const TpTermFrame *tablepro_terminal_view_fetch(TpTermView *view);

// The text that reached the screen since the last announcement, UTF-8 and out_len bytes long, for a screen reader to
// speak. Valid until the next announcement call or the free. Null, with out_len 0, when nothing is new.
const uint8_t *tablepro_terminal_view_announcement(TpTermView *view, uint64_t *out_len);

// The text model a screen reader reads, built from the frame the view last fetched and never from the live terminal, so
// it holds only what the view drew; before the first fetch it is one empty line. Offsets are UTF-16 units. An offset
// inside a character, such as between a surrogate pair's halves, counts as its start. Every pointer, text and rect is
// valid until the view's next fetch or its free. A null view or a null out pointer answers null, false or 0.

// The whole text, out_len UTF-8 bytes and out_utf16_len UTF-16 units, one line per row with "\n" between them. A row's
// trailing blanks are left out, except before the caret and on a row that soft-wraps into the next.
const uint8_t *tablepro_terminal_view_text(TpTermView *view, uint64_t *out_len, uint64_t *out_utf16_len);

// At least 1 for a view.
uint64_t tablepro_terminal_view_line_count(TpTermView *view);

// A line's start, and its end before its "\n". False past the last line.
bool tablepro_terminal_view_line_range(TpTermView *view, uint64_t line, uint64_t *out_start, uint64_t *out_end);

// The line holding offset; a "\n" belongs to its line and the text's end to the last. False past the end.
bool tablepro_terminal_view_line_at(TpTermView *view, uint64_t offset, uint64_t *out_line);

// The text from start to end as UTF-8, out_len bytes. Null when start is past end or end is past the text.
const uint8_t *tablepro_terminal_view_slice(TpTermView *view, uint64_t start, uint64_t end, uint64_t *out_len);

// The offset of the character on cell (x, y); both halves of a wide cell give its start, and a cell past a row's text
// gives the row's end. False for a cell outside the frame.
bool tablepro_terminal_view_cell_offset(TpTermView *view, uint32_t x, uint32_t y, uint64_t *out_offset);

// The cells of the character at offset. A line's end, where the caret sits after its text, is the cell after it.
bool tablepro_terminal_view_offset_cell(TpTermView *view, uint64_t offset, TpTermCellRect *out_rect);

// One rect per line the range from start to end covers, written into out_rects up to capacity; returns how many there
// are, so a caller can pass a larger buffer. An empty range is the caret's cell.
uint64_t tablepro_terminal_view_range_rects(
    TpTermView *view, uint64_t start, uint64_t end, TpTermCellRect *out_rects, uint64_t capacity);

// False when the cursor is hidden by scrolling away from it. With a wrap pending, the caret is past the cell the program
// filled.
bool tablepro_terminal_view_caret(TpTermView *view, uint64_t *out_offset);

// The selection from its first cell to past its last character. False with nothing selected.
bool tablepro_terminal_view_selection(TpTermView *view, uint64_t *out_start, uint64_t *out_end);

// The URI of a link id the last fetched frame's cells carry, out_len UTF-8 bytes. Null for 0 or an id the frame lacks.
const uint8_t *tablepro_terminal_view_link_uri(TpTermView *view, uint32_t id, uint64_t *out_len);

// Frees a view TerminalSession.openView() returned, once. The session can then open another.
void tablepro_terminal_view_free(TpTermView *view);
