using System.Text;

namespace TablePro.DataGrid.Model;

[Flags]
public enum CellState : ushort
{
    None = 0,
    Null = 1,

    // The core cut the value at the fetch's cap. The text ends with an ellipsis the grid draws apart.
    Truncated = 2,

    RightToLeft = 4,

    // Outside what the data held when the block was read.
    Missing = 8,

    // The core shows control characters as spaces and a kept line break as LF, so a copy reads such text whole.
    Lossy = 16,

    // A cell of a data row the user changed.
    Modified = 32,

    // Any cell of a new row.
    Inserted = 64,

    // Any cell of a row marked for delete; it keeps the data's text.
    Deleted = 128,

    // The server's value, with no text: the grid draws its DefaultText.
    Default = 256,

    // A value the driver could not read: the text is its type's name, and a copy leaves it out.
    Unreadable = 512,
}

public readonly ref struct CellText(ReadOnlySpan<char> text, CellState state)
{
    public ReadOnlySpan<char> Text { get; } = text;

    public CellState State { get; } = state;

    public bool IsNull => (State & CellState.Null) != 0;

    public bool IsDefault => (State & CellState.Default) != 0;

    public bool IsTruncated => (State & CellState.Truncated) != 0;

    public bool IsRightToLeft => (State & CellState.RightToLeft) != 0;
}

// Refilled in place, so a scrolling grid makes no string or array per cell once its blocks exist.
public sealed class CellBlock
{
    public const char Ellipsis = '…';

    private char[] _chars = new char[8192];
    private int[] _starts = new int[1];
    private CellState[] _flags = [];
    private int _length;
    private int _cells;

    public int FirstRow { get; private set; }

    public int RowCount { get; private set; }

    public int FirstColumn { get; private set; }

    public int ColumnCount { get; private set; }

    public int MaxCharacters { get; private set; }

    // Line breaks stay in the text as LF, for a grid that wraps its cells; off, they are spaces.
    public bool KeepsLineBreaks { get; private set; }

    internal long LastUse { get; set; }

    public bool Covers(int row, int column) =>
        row >= FirstRow && row < FirstRow + RowCount && column >= FirstColumn && column < FirstColumn + ColumnCount;

    public void Reset(int firstRow, int rowCount, int firstColumn, int columnCount, int maxCharacters,
        bool keepsLineBreaks = false)
    {
        KeepsLineBreaks = keepsLineBreaks;
        FirstRow = firstRow;
        RowCount = Math.Max(0, rowCount);
        FirstColumn = firstColumn;
        ColumnCount = Math.Max(0, columnCount);
        MaxCharacters = maxCharacters;
        var cells = RowCount * ColumnCount;
        if (_starts.Length < cells + 1)
        {
            _starts = new int[cells + 1];
            _flags = new CellState[cells];
        }
        _length = 0;
        _cells = 0;
        _starts[0] = 0;
    }

    public void AddNull(CellState marks = CellState.None) => Close(CellState.Null | marks);

    public void AddDefault(CellState marks = CellState.None) => Close(CellState.Default | marks);

    // The type's name alone: the grid words what the cell shows around it.
    public void AddUnreadable(ReadOnlySpan<byte> typeName)
    {
        Reserve(Encoding.UTF8.GetMaxCharCount(typeName.Length));
        var start = _length;
        _length += Encoding.UTF8.GetChars(typeName, _chars.AsSpan(_length));
        Finish(start, truncated: false, lossy: false, CellState.Unreadable);
    }

    // Grows the buffer once for a window's text, where adding cell by cell would grow it several times.
    public void EnsureCapacity(int characters) => Reserve(characters - _length, exact: true);

    public void Add(ReadOnlySpan<byte> utf8, bool truncated, bool lossy = false)
    {
        Reserve(Encoding.UTF8.GetMaxCharCount(utf8.Length) + 1);
        var start = _length;
        _length += Encoding.UTF8.GetChars(utf8, _chars.AsSpan(_length));
        Finish(start, truncated, lossy, CellState.None);
    }

    // A cell another block already read, copied as it is, with the marks added.
    public void Add(CellText cell, CellState marks = CellState.None)
    {
        Reserve(cell.Text.Length);
        cell.Text.CopyTo(_chars.AsSpan(_length));
        _length += cell.Text.Length;
        Close(cell.State | marks);
    }

    public void Add(ReadOnlySpan<char> text, bool truncated, bool lossy = false)
    {
        Reserve(text.Length + 1);
        var start = _length;
        text.CopyTo(_chars.AsSpan(_length));
        _length += text.Length;
        Finish(start, truncated, lossy, CellState.None);
    }

    // Text the user typed, shown as the core shows a value: cut at the cap, control characters and breaks as spaces.
    // `isStart` says the text is only the start of the value, so it is marked as cut at any length.
    public void AddTyped(ReadOnlySpan<char> text, CellState marks, bool isStart = false)
    {
        var cut = isStart;
        if (MaxCharacters > 0 && text.Length > MaxCharacters)
        {
            cut = true;
            var end = char.IsHighSurrogate(text[MaxCharacters - 1]) ? MaxCharacters - 1 : MaxCharacters;
            text = text[..end];
        }
        Reserve(text.Length + 1);
        var start = _length;
        var lossy = false;
        for (var index = 0; index < text.Length; index++)
        {
            var character = text[index];
            if (KeepsLineBreaks && IsLineBreak(character))
            {
                if (character == '\r' && index + 1 < text.Length && text[index + 1] == '\n')
                {
                    index++;
                }
                // A copy takes the break the user typed, not the LF it shows as.
                lossy = true;
                _chars[_length++] = '\n';
                continue;
            }
            var shown = IsLineBreak(character) || char.IsControl(character) ? ' ' : character;
            // In a block that keeps breaks a space may stand for a tab, as in the core's text.
            lossy |= shown != character || (KeepsLineBreaks && shown == ' ');
            _chars[_length++] = shown;
        }
        if (!cut)
        {
            _length = start + TrimLastBreak(_chars.AsSpan(start, _length - start)).Length;
        }
        Finish(start, cut, lossy, marks);
    }

    // The forms every TablePro grid breaks a line at: LF, VT, FF, CR, NEL and the line and paragraph separators.
    public static bool IsLineBreak(char character) =>
        character is (>= '\n' and <= '\r') or '\u0085' or '\u2028' or '\u2029';

    // A value's last line break starts no line of its own in a wrapped cell.
    public static ReadOnlySpan<char> TrimLastBreak(ReadOnlySpan<char> text) =>
        text.Length > 0 && text[^1] == '\n' ? text[..^1] : text;

    // The span stays valid until the block is refilled.
    public CellText Get(int row, int column)
    {
        var cell = ((column - FirstColumn) * RowCount) + (row - FirstRow);
        if (!Covers(row, column) || cell >= _cells)
        {
            return new CellText([], CellState.Missing);
        }
        var start = _starts[cell];
        return new CellText(_chars.AsSpan(start, _starts[cell + 1] - start), _flags[cell]);
    }

    private void Finish(int start, bool truncated, bool lossy, CellState marks)
    {
        var flags = marks;
        if (TextDirection.IsRightToLeft(_chars.AsSpan(start, _length - start)))
        {
            flags |= CellState.RightToLeft;
        }
        if (lossy)
        {
            flags |= CellState.Lossy;
        }
        if (truncated)
        {
            _chars[_length++] = Ellipsis;
            flags |= CellState.Truncated;
        }
        Close(flags);
    }

    private void Close(CellState flags)
    {
        if (_cells >= _flags.Length)
        {
            throw new InvalidOperationException("The block holds the cells Reset asked for.");
        }
        _flags[_cells] = flags;
        _cells++;
        _starts[_cells] = _length;
    }

    private void Reserve(int more, bool exact = false)
    {
        if (_length + more <= _chars.Length)
        {
            return;
        }
        var grown = new char[exact ? _length + more : Math.Max(_chars.Length * 2, _length + more)];
        _chars.AsSpan(0, _length).CopyTo(grown);
        _chars = grown;
    }
}
