using System.Runtime.InteropServices;
using System.Text;
using TablePro.Interop.Native;

namespace TablePro.Interop;

// Keeps its buffers between fetches, so a cursor belongs to one thread at a time, such as the grid's UI thread.
public sealed unsafe class ResultCursor : IDisposable
{
    private readonly CursorHandle _handle;

    // The core's cursor keeps its format, so it is told only of a change.
    private GridDateFormat _dateFormat = GridDateFormat.Iso;

    internal ResultCursor(ulong address)
    {
        _handle = new CursorHandle(checked((nint)address));
    }

    internal long Generation { get; private set; }

    // Cells cut at maxCharacters on one line, or with each line break kept as one LF; readable until the next fetch.
    public ResultWindow Fetch(long firstRow, int rowCount, int firstColumn, int columnCount, int maxCharacters,
        bool keepLineBreaks = false, GridDateFormat dateFormat = GridDateFormat.Iso)
    {
        ArgumentOutOfRangeException.ThrowIfNegative(firstRow);
        ArgumentOutOfRangeException.ThrowIfNegative(rowCount);
        ArgumentOutOfRangeException.ThrowIfNegative(firstColumn);
        ArgumentOutOfRangeException.ThrowIfNegative(columnCount);
        ArgumentOutOfRangeException.ThrowIfNegative(maxCharacters);
        ObjectDisposedException.ThrowIf(_handle.IsClosed, this);
        var added = false;
        try
        {
            _handle.DangerousAddRef(ref added);
            var cursor = (TpCursor*)_handle.DangerousGetHandle();
            if (dateFormat != _dateFormat)
            {
                WindowMethods.tablepro_cursor_set_date_format(cursor, (uint)Mapping.DateFormat(dateFormat));
                _dateFormat = dateFormat;
            }

            var window = keepLineBreaks
                ? WindowMethods.tablepro_cursor_fetch_lines(cursor, (ulong)firstRow, (uint)rowCount, (uint)firstColumn,
                    (uint)columnCount, (uint)maxCharacters)
                : WindowMethods.tablepro_cursor_fetch(cursor, (ulong)firstRow, (uint)rowCount, (uint)firstColumn,
                    (uint)columnCount, (uint)maxCharacters);
            Generation++;
            if (window == null)
            {
                throw new ArgumentOutOfRangeException(
                    nameof(maxCharacters),
                    "The window's text could pass 4 GiB. Ask for fewer cells or characters.");
            }

            return new ResultWindow(this, window, Generation);
        }
        finally
        {
            if (added)
            {
                _handle.DangerousRelease();
            }
        }
    }

    public void Dispose()
    {
        Generation++;
        _handle.Dispose();
    }

    private sealed class CursorHandle : SafeHandle
    {
        public CursorHandle(nint address)
            : base(IntPtr.Zero, ownsHandle: true)
        {
            SetHandle(address);
        }

        public override bool IsInvalid => handle == IntPtr.Zero;

        protected override bool ReleaseHandle()
        {
            WindowMethods.tablepro_cursor_free((TpCursor*)handle);
            return true;
        }
    }
}

// Rows and columns count from the window's first. Each read checks no later fetch or dispose replaced its memory.
public readonly unsafe ref struct ResultWindow
{
    private readonly ResultCursor _cursor;
    private readonly TpWindow* _window;
    private readonly long _generation;

    internal ResultWindow(ResultCursor cursor, TpWindow* window, long generation)
    {
        _cursor = cursor;
        _window = window;
        _generation = generation;
    }

    public long FirstRow => (long)Window->first_row;

    // The set's rows at the moment its cells were read.
    public long TotalRows => (long)Window->total_rows;

    public int RowCount => (int)Window->row_count;

    public int FirstColumn => (int)Window->first_column;

    public int ColumnCount => (int)Window->column_count;

    public bool IsFinished => Window->finished != 0;

    private TpWindow* Window
    {
        get
        {
            if (_cursor is null || _cursor.Generation != _generation)
            {
                throw new InvalidOperationException("A later fetch or a dispose replaced this window.");
            }

            return _window;
        }
    }

    public ValueKind GetColumnKind(int column)
    {
        ArgumentOutOfRangeException.ThrowIfNegative(column);
        ArgumentOutOfRangeException.ThrowIfGreaterThanOrEqual(column, ColumnCount);
        return (ValueKind)Window->column_kinds[column];
    }

    // Says what GetRaw means. A NULL cell has its column's kind.
    public ValueKind GetKind(int row, int column) => (ValueKind)Window->cell_kinds[Cell(row, column)];

    public bool IsNull(int row, int column) => Bit(Window->nulls, Cell(row, column));

    // Cut at the fetch's character cap.
    public bool IsTruncated(int row, int column) => Bit(Window->truncated, Cell(row, column));

    // Read by the cell's ValueKind, for locale formatting.
    public long GetRaw(int row, int column) => Window->raw[Cell(row, column)];

    public ReadOnlySpan<byte> GetUtf8(int row, int column)
    {
        var cell = Cell(row, column);
        var window = Window;
        var start = window->offsets[cell];
        return new ReadOnlySpan<byte>(window->text + start, (int)(window->offsets[cell + 1] - start));
    }

    // Null for SQL NULL.
    public string? GetText(int row, int column) =>
        IsNull(row, column) ? null : Encoding.UTF8.GetString(GetUtf8(row, column));

    private int Cell(int row, int column)
    {
        ArgumentOutOfRangeException.ThrowIfNegative(row);
        ArgumentOutOfRangeException.ThrowIfNegative(column);
        ArgumentOutOfRangeException.ThrowIfGreaterThanOrEqual(row, RowCount);
        ArgumentOutOfRangeException.ThrowIfGreaterThanOrEqual(column, ColumnCount);
        return (column * RowCount) + row;
    }

    private static bool Bit(byte* bits, int index) => (bits[index >> 3] & (1 << (index & 7))) != 0;
}
