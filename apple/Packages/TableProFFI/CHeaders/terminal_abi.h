// The terminal frame ABI of core/crates/ffi/src/terminal_abi.rs, for the Swift TableProFFIC module. These raw extern "C"
// functions are not UniFFI, so they are declared here by hand and pinned to the Rust structs by the layout test in
// terminal_abi.rs. Windows reads the same ABI through csbindgen. build-core.sh copies this into the generated include
// directory and adds it to the module map. A core built without its terminal feature answers null to every call.
#pragma once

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

// The viewport, valid until the view's next fetch or its free. Cells are row major, rows * cols of them. A cursor_color
// with alpha 0 is the foreground; cursor_style is 0 block, 1 bar, 2 underline, 3 hollow block. screen is 0 for the
// primary screen and 1 for the alternate one. full_redraw is 1 when every row must be drawn, not only the dirty ones.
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
} TpTermFrame;

// The one view of a session, opened by TerminalSession.openView(). One thread reads it at a time.
typedef struct TpTermView TpTermView;

// Packs the viewport. Null when view is null or the frame could not be read. The view keeps the last screen after the
// session closes.
const TpTermFrame *tablepro_terminal_view_fetch(TpTermView *view);

// The text that reached the screen since the last announcement, UTF-8 and out_len bytes long, for a screen reader to
// speak. Valid until the next announcement call or the free. Null, with out_len 0, when nothing is new.
const uint8_t *tablepro_terminal_view_announcement(TpTermView *view, uint64_t *out_len);

// Frees a view TerminalSession.openView() returned, once. The session can then open another.
void tablepro_terminal_view_free(TpTermView *view);
