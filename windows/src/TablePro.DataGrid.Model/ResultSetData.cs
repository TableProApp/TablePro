using System.Text;
using TablePro.Interop;

namespace TablePro.DataGrid.Model;

// A result set of the core as grid data. Windows come from the core's C ABI (ResultCursor.Fetch), formatted there.
public sealed class ResultSetData : IGridData
{
    private readonly ResultSet _set;
    private readonly string[] _names;

    public ResultSetData(ResultSet set, IReadOnlyList<ResultColumn> columns)
    {
        ArgumentNullException.ThrowIfNull(set);
        ArgumentNullException.ThrowIfNull(columns);
        _set = set;
        _names = [.. columns.Select(column => column.Name)];
    }

    // Read when the grid is given the data and on its RowsChanged, after the run's RowsAppended.
    public int RowCount => (int)Math.Min(int.MaxValue, _set.RowCount);

    public int ColumnCount => _names.Length;

    public string GetColumnName(int column) => _names[column];

    public IGridReader OpenReader() => new Reader(_set);

    private sealed class Reader(ResultSet set) : IGridReader
    {
        private readonly ResultCursor _cursor = set.OpenCursor();

        public bool KeepsLineBreaks { get; set; }

        public GridDateFormat DateFormat { get; set; }

        public void Read(int firstRow, int rowCount, int firstColumn, int columnCount, int maxCharacters, CellBlock block)
        {
            var keeps = KeepsLineBreaks;
            var window = _cursor.Fetch(firstRow, rowCount, firstColumn, columnCount, maxCharacters, keeps, DateFormat);
            block.Reset(firstRow, window.RowCount, firstColumn, window.ColumnCount, maxCharacters, keeps);
            var characters = 0;
            for (var column = 0; column < window.ColumnCount; column++)
            {
                for (var row = 0; row < window.RowCount; row++)
                {
                    // One more for a cut mark.
                    characters += Encoding.UTF8.GetCharCount(window.GetUtf8(row, column)) + 1;
                }
            }
            block.EnsureCapacity(characters);
            for (var column = 0; column < window.ColumnCount; column++)
            {
                for (var row = 0; row < window.RowCount; row++)
                {
                    if (window.IsNull(row, column))
                    {
                        block.AddNull();
                    }
                    else if (window.GetKind(row, column) == ValueKind.Undecodable)
                    {
                        block.AddUnreadable(window.GetUtf8(row, column));
                    }
                    else
                    {
                        var text = window.GetUtf8(row, column);
                        var truncated = window.IsTruncated(row, column);
                        // A kept break may stand for CR LF or another form, as a space may for a tab.
                        var lossy = IsText(window.GetKind(row, column))
                            && (text.Contains((byte)' ') || (keeps && text.Contains((byte)'\n')));
                        // A value's last line break starts no line of its own in a wrapped cell.
                        if (keeps && !truncated && text.Length > 0 && text[^1] == (byte)'\n')
                        {
                            text = text[..^1];
                        }
                        block.Add(text, truncated, lossy);
                    }
                }
            }
        }

        public string? ReadWhole(int row, int column) => set.GetCellText(row, column);

        // Kinds the core formats itself hold no control characters; the others are the value's own text.
        private static bool IsText(ValueKind kind) => kind is not (ValueKind.Bool or ValueKind.Integer
            or ValueKind.UnsignedInteger or ValueKind.WideInteger or ValueKind.Float or ValueKind.Decimal or ValueKind.Uuid
            or ValueKind.Date or ValueKind.Time or ValueKind.TimeWithOffset or ValueKind.Timestamp
            or ValueKind.TimestampWithOffset or ValueKind.Bytes);

        public void Dispose() => _cursor.Dispose();
    }
}
