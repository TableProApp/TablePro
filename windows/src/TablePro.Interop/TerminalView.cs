using System.Runtime.InteropServices;
using System.Text;
using TablePro.Interop.Native;

namespace TablePro.Interop;

public enum TerminalCursorStyle
{
    Block,
    Bar,
    Underline,
    HollowBlock,
}

public enum TerminalUnderline
{
    None,
    Plain,
    Twice,
    Curly,
    Dotted,
    Dashed,
}

// TpTermRow as the core lays it out, read in place. An equal (screen, Id) is the same row across frames, whatever its
// row on screen.
[StructLayout(LayoutKind.Sequential)]
public readonly struct TerminalFrameRow : IEquatable<TerminalFrameRow>
{
    private readonly ulong _id0;
    private readonly ulong _id1;
    private readonly uint _y;
    private readonly uint _flags;
    private readonly uint _selectionStart;
    private readonly uint _selectionEnd;

    public UInt128 Id => new(_id1, _id0);

    public int Y => (int)_y;

    // Not drawn since the last frame; a frame with FullRedraw redraws every row anyway.
    public bool IsDirty => (_flags & TerminalMethods.TP_TERM_ROW_DIRTY) != 0;

    // Columns SelectionStart to SelectionEnd, the end not included, are selected.
    public bool IsSelected => (_flags & TerminalMethods.TP_TERM_ROW_SELECTED) != 0;

    // The row soft-wraps into the next.
    public bool IsWrapped => (_flags & TerminalMethods.TP_TERM_ROW_WRAPPED) != 0;

    public int SelectionStart => (int)_selectionStart;

    public int SelectionEnd => (int)_selectionEnd;

    public static bool operator ==(TerminalFrameRow left, TerminalFrameRow right) => left.Equals(right);

    public static bool operator !=(TerminalFrameRow left, TerminalFrameRow right) => !left.Equals(right);

    public bool Equals(TerminalFrameRow other) =>
        _id0 == other._id0 && _id1 == other._id1 && _y == other._y && _flags == other._flags
        && _selectionStart == other._selectionStart && _selectionEnd == other._selectionEnd;

    public override bool Equals(object? obj) => obj is TerminalFrameRow other && Equals(other);

    public override int GetHashCode() => HashCode.Combine(_id0, _id1, _y, _flags, _selectionStart, _selectionEnd);
}

// TpTermCell as the core lays it out. Colors are 0xRRGGBBAA and already resolved, inverse included; an underline color
// with alpha 0 is the foreground.
[StructLayout(LayoutKind.Sequential)]
public readonly struct TerminalFrameCell : IEquatable<TerminalFrameCell>
{
    private readonly uint _textOffset;
    private readonly uint _foreground;
    private readonly uint _background;
    private readonly uint _underlineColor;
    private readonly ushort _flags;
    private readonly byte _width;
    private readonly byte _reserved;

    internal int TextOffset => (int)_textOffset;

    public uint Foreground => _foreground;

    public uint Background => _background;

    public uint UnderlineColor => _underlineColor;

    // 0 for the spacer after a wide character, else 1 or 2.
    public int Width => _width;

    public bool IsBold => Has(TerminalMethods.TP_TERM_CELL_BOLD);

    public bool IsItalic => Has(TerminalMethods.TP_TERM_CELL_ITALIC);

    public bool IsFaint => Has(TerminalMethods.TP_TERM_CELL_FAINT);

    public bool IsBlinking => Has(TerminalMethods.TP_TERM_CELL_BLINK);

    public bool IsInverse => Has(TerminalMethods.TP_TERM_CELL_INVERSE);

    public bool IsInvisible => Has(TerminalMethods.TP_TERM_CELL_INVISIBLE);

    public bool IsStruckThrough => Has(TerminalMethods.TP_TERM_CELL_STRIKETHROUGH);

    public bool IsOverlined => Has(TerminalMethods.TP_TERM_CELL_OVERLINE);

    public bool HasLink => Has(TerminalMethods.TP_TERM_CELL_HYPERLINK);

    public bool IsSearchMatch => Has(TerminalMethods.TP_TERM_CELL_SEARCH_MATCH);

    public bool IsCurrentSearchMatch => Has(TerminalMethods.TP_TERM_CELL_SEARCH_CURRENT);

    public TerminalUnderline Underline =>
        (TerminalUnderline)Math.Min(
            (_flags & TerminalMethods.TP_TERM_CELL_UNDERLINE_MASK) >> TerminalMethods.TP_TERM_CELL_UNDERLINE_SHIFT,
            (int)TerminalUnderline.Dashed);

    // The flags a renderer keys a style on: weight, slant, faint and the lines.
    public ushort StyleBits => _flags;

    public static bool operator ==(TerminalFrameCell left, TerminalFrameCell right) => left.Equals(right);

    public static bool operator !=(TerminalFrameCell left, TerminalFrameCell right) => !left.Equals(right);

    public bool Equals(TerminalFrameCell other) =>
        _textOffset == other._textOffset && _foreground == other._foreground && _background == other._background
        && _underlineColor == other._underlineColor && _flags == other._flags && _width == other._width
        && _reserved == other._reserved;

    public override bool Equals(object? obj) => obj is TerminalFrameCell other && Equals(other);

    public override int GetHashCode() =>
        HashCode.Combine(_textOffset, _foreground, _background, _underlineColor, _flags, _width);

    private bool Has(ushort bit) => (_flags & bit) != 0;
}

// The viewport as the view last fetched it, valid until the view's next fetch or its disposal. Cells are row major.
public readonly unsafe ref struct TerminalFrame
{
    private readonly TpTermFrame* _frame;

    internal TerminalFrame(TpTermFrame* frame)
    {
        _frame = frame;
        Rows = frame->row_data == null
            ? []
            : MemoryMarshal.Cast<TpTermRow, TerminalFrameRow>(new ReadOnlySpan<TpTermRow>(frame->row_data, (int)frame->row_count));
        Cells = frame->cells == null
            ? []
            : MemoryMarshal.Cast<TpTermCell, TerminalFrameCell>(new ReadOnlySpan<TpTermCell>(frame->cells, (int)frame->cell_count));
        Text = frame->text == null ? [] : new ReadOnlySpan<byte>(frame->text, (int)frame->text_len);
        Links = frame->links == null ? [] : new ReadOnlySpan<uint>(frame->links, (int)frame->link_count);
    }

    public ulong Generation => _frame->generation;

    // The scrollback and screen in rows, and the window the viewport shows of it.
    public long ScrollbarTotal => (long)_frame->scrollbar_total;

    public long ScrollbarOffset => (long)_frame->scrollbar_offset;

    public long ScrollbarLength => (long)_frame->scrollbar_len;

    public uint Foreground => _frame->foreground;

    public uint Background => _frame->background;

    // The alternate screen keeps no scrollback.
    public bool IsAlternateScreen => _frame->screen == 1;

    public int Columns => (int)_frame->cols;

    public int RowCount => (int)_frame->rows;

    public int CursorX => (int)_frame->cursor_x;

    public int CursorY => (int)_frame->cursor_y;

    // Alpha 0 is the foreground.
    public uint CursorColor => _frame->cursor_color;

    public TerminalCursorStyle CursorStyle =>
        _frame->cursor_style <= (uint)TerminalCursorStyle.HollowBlock ? (TerminalCursorStyle)_frame->cursor_style : TerminalCursorStyle.Block;

    public bool CursorVisible => (_frame->cursor_flags & TerminalMethods.TP_TERM_CURSOR_VISIBLE) != 0;

    public bool CursorBlinking => (_frame->cursor_flags & TerminalMethods.TP_TERM_CURSOR_BLINKING) != 0;

    // False when the viewport is scrolled away from the cursor.
    public bool CursorInViewport => (_frame->cursor_flags & TerminalMethods.TP_TERM_CURSOR_IN_VIEWPORT) != 0;

    // The program turned echo off, as for a password.
    public bool PasswordInput => (_frame->cursor_flags & TerminalMethods.TP_TERM_CURSOR_PASSWORD_INPUT) != 0;

    public bool PendingWrap => (_frame->cursor_flags & TerminalMethods.TP_TERM_CURSOR_PENDING_WRAP) != 0;

    public bool FullRedraw => _frame->full_redraw != 0;

    public ReadOnlySpan<TerminalFrameRow> Rows { get; }

    public ReadOnlySpan<TerminalFrameCell> Cells { get; }

    // UTF-8, each cell's run from its offset to the next cell's.
    public ReadOnlySpan<byte> Text { get; }

    // One link id per cell, 0 for none; empty when no cell holds a link.
    public ReadOnlySpan<uint> Links { get; }

    public int LinkCount => (int)_frame->link_id_count;

    // A blank or spacer cell holds none.
    public ReadOnlySpan<byte> CellText(int index)
    {
        var cells = Cells;
        if ((uint)index >= (uint)cells.Length)
        {
            return [];
        }

        var start = cells[index].TextOffset;
        var end = index + 1 < cells.Length ? cells[index + 1].TextOffset : Text.Length;
        return start >= 0 && end >= start && end <= Text.Length ? Text[start..end] : [];
    }

    public uint LinkAt(int column, int row)
    {
        if ((uint)column >= (uint)Columns || (uint)row >= (uint)RowCount)
        {
            return 0;
        }

        var index = (row * Columns) + column;
        return index < Links.Length ? Links[index] : 0;
    }
}

// A cell rect of the text model: column X and viewport row Y, width and height in cells.
public readonly record struct TerminalCellRect(int X, int Y, int Width, int Height);

// The one view of a session. Belongs to one thread, the UI thread that draws it. The text model is the frame the view
// last fetched, never the live terminal, in UTF-16 offsets; each answer is good until the next fetch.
public sealed unsafe class TerminalView : IDisposable
{
    private TpTermView* _view;
    private ulong _textGeneration = ulong.MaxValue;
    private string _text = string.Empty;
    private ulong _generation = ulong.MaxValue;

    internal TerminalView(ulong address)
    {
        _view = (TpTermView*)checked((nint)address);
    }

    public bool IsDisposed => _view == null;

    // False when no frame could be read; the frame is valid until the next Fetch.
    public bool TryFetch(out TerminalFrame frame)
    {
        frame = default;
        if (_view == null)
        {
            return false;
        }

        var fetched = TerminalMethods.tablepro_terminal_view_fetch(_view);
        if (fetched == null)
        {
            return false;
        }

        _generation = fetched->generation;
        frame = new TerminalFrame(fetched);
        return true;
    }

    // The lines that are new since the last call, for a screen reader to say; null when there are none.
    public string? TakeAnnouncement()
    {
        if (_view == null)
        {
            return null;
        }

        ulong length;
        var text = TerminalMethods.tablepro_terminal_view_announcement(_view, &length);
        return text == null || length == 0 ? null : Utf8(text, length);
    }

    public string Text
    {
        get
        {
            if (_view == null)
            {
                return string.Empty;
            }

            if (_textGeneration != _generation)
            {
                ulong length, utf16;
                var text = TerminalMethods.tablepro_terminal_view_text(_view, &length, &utf16);
                _text = text == null || length == 0 ? string.Empty : Utf8(text, length);
                _textGeneration = _generation;
            }

            return _text;
        }
    }

    public int LineCount => _view == null ? 0 : (int)TerminalMethods.tablepro_terminal_view_line_count(_view);

    // The line's text runs from Start to End, before its line break.
    public (int Start, int End)? LineRange(int line)
    {
        ulong start, end;
        return _view != null && line >= 0 && TerminalMethods.tablepro_terminal_view_line_range(_view, (ulong)line, &start, &end)
            ? ((int)start, (int)end)
            : null;
    }

    public int? LineAt(int offset)
    {
        ulong line;
        return _view != null && offset >= 0 && TerminalMethods.tablepro_terminal_view_line_at(_view, (ulong)offset, &line)
            ? (int)line
            : null;
    }

    public int? OffsetOfCell(int x, int y)
    {
        ulong offset;
        return _view != null && x >= 0 && y >= 0
            && TerminalMethods.tablepro_terminal_view_cell_offset(_view, (uint)x, (uint)y, &offset)
                ? (int)offset
                : null;
    }

    public TerminalCellRect? CellOfOffset(int offset)
    {
        TpTermCellRect rect;
        return _view != null && offset >= 0 && TerminalMethods.tablepro_terminal_view_offset_cell(_view, (ulong)offset, &rect)
            ? new TerminalCellRect((int)rect.x, (int)rect.y, (int)rect.width, (int)rect.height)
            : null;
    }

    // One rect per row the range covers.
    public IReadOnlyList<TerminalCellRect> RangeRects(int start, int end)
    {
        if (_view == null || start < 0 || end < start)
        {
            return [];
        }

        var count = TerminalMethods.tablepro_terminal_view_range_rects(_view, (ulong)start, (ulong)end, null, 0);
        if (count == 0)
        {
            return [];
        }

        var rects = new TpTermCellRect[(int)count];
        fixed (TpTermCellRect* buffer = rects)
        {
            count = Math.Min(count, TerminalMethods.tablepro_terminal_view_range_rects(_view, (ulong)start, (ulong)end, buffer, (ulong)rects.Length));
        }

        return [.. rects.Take((int)count).Select(rect => new TerminalCellRect((int)rect.x, (int)rect.y, (int)rect.width, (int)rect.height))];
    }

    public int? Caret
    {
        get
        {
            ulong offset;
            return _view != null && TerminalMethods.tablepro_terminal_view_caret(_view, &offset) ? (int)offset : null;
        }
    }

    public (int Start, int End)? Selection
    {
        get
        {
            ulong start, end;
            return _view != null && TerminalMethods.tablepro_terminal_view_selection(_view, &start, &end)
                ? ((int)start, (int)end)
                : null;
        }
    }

    // The URI of a link id in the last fetched frame.
    public string? LinkUri(uint id)
    {
        if (_view == null || id == 0)
        {
            return null;
        }

        ulong length;
        var uri = TerminalMethods.tablepro_terminal_view_link_uri(_view, id, &length);
        return uri == null || length == 0 ? null : Utf8(uri, length);
    }

    public void Dispose()
    {
        if (_view == null)
        {
            return;
        }

        TerminalMethods.tablepro_terminal_view_free(_view);
        _view = null;
    }

    private static string Utf8(byte* text, ulong length) => Encoding.UTF8.GetString(text, checked((int)length));
}
