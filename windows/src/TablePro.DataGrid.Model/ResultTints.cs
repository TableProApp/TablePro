using Interop = TablePro.Interop;

namespace TablePro.DataGrid.Model;

// A result grid's highlight rules and find marks, read from the core a block of rows at a time and kept until the
// rows, the edits, the rules or the matches change.
public sealed class ResultTints : IGridTints, IDisposable
{
    private const int BlockRows = 64;
    private const int KeptBlocks = 256;

    private readonly IGridData _data;
    private readonly Dictionary<long, Block> _blocks = [];
    private Interop.GridHighlighter? _highlighter;
    private Interop.GridFind? _find;
    private Interop.FoundCell? _current;

    public ResultTints(IGridData data)
    {
        ArgumentNullException.ThrowIfNull(data);
        _data = data;
    }

    public Interop.GridFind? Find => _find;

    // The tints take the highlighter and dispose it with the next one.
    public void SetHighlighter(Interop.GridHighlighter? highlighter)
    {
        _highlighter?.Dispose();
        _highlighter = highlighter is { IsEmpty: false } ? highlighter : null;
        if (_highlighter is null)
        {
            highlighter?.Dispose();
        }
        else
        {
            _highlighter.SetOverlay(Overlay());
        }
        _blocks.Clear();
    }

    // The matches drawn and the one the find is on; the tints take the find and dispose it with the next one.
    public void SetFind(Interop.GridFind? find, Interop.FoundCell? current)
    {
        if (!ReferenceEquals(find, _find))
        {
            _find?.Dispose();
            _find = find;
        }
        _current = find is null ? null : current;
        _blocks.Clear();
    }

    public void SetCurrent(Interop.FoundCell? current) => _current = _find is null ? null : current;

    // The edits the grid draws changed, or rows arrived: what the rules read moved.
    public void Refresh()
    {
        _highlighter?.SetOverlay(Overlay());
        _blocks.Clear();
    }

    public GridTint TintOf(int row, int column)
    {
        if ((_highlighter is null && _find is null) || row < 0 || column < 0 || column >= _data.ColumnCount)
        {
            return default;
        }
        var dataColumn = _data is EditedGridData edited ? edited.DataColumn(column) : column;
        var start = row / BlockRows * (long)BlockRows;
        if (!_blocks.TryGetValue(start, out var block))
        {
            if (_blocks.Count >= KeptBlocks)
            {
                _blocks.Clear();
            }
            block = Read(start);
            _blocks[start] = block;
        }
        var find = _current is { } current && current.Row == row && current.Column == dataColumn
            ? FindMark.Current
            : block.Matches.Contains((row, dataColumn)) ? FindMark.Match : FindMark.None;
        Interop.HighlightColor? highlight = block.Cells.TryGetValue((row, dataColumn), out var cell)
            ? cell
            : block.Rows.TryGetValue(row, out var color) ? color : null;
        return new GridTint(highlight, find);
    }

    // The pending edits as the grid draws them, by place, for the core's rules and find.
    public Interop.PendingOverlay Overlay()
    {
        if (_data is not EditedGridData edited)
        {
            return new Interop.PendingOverlay([], [], [], []);
        }
        var edits = edited.Edits;
        var cells = edits.Cells
            .Select(pair => new Interop.OverlayCell(pair.Key.Row, pair.Key.Column, Pending(pair.Value)))
            .ToList();
        var drafts = Enumerable.Range(0, edits.AddedRows)
            .Select(row => (IReadOnlyList<Interop.PendingCell>)[.. edits.AddedRow(row).Select(Pending)])
            .ToList();
        return new Interop.PendingOverlay(cells, [], [], drafts);
    }

    // The set's columns in the order the grid shows them, hidden ones left out.
    public IReadOnlyList<int> ShownColumns() =>
        _data is EditedGridData edited ? edited.ColumnOrder : [.. Enumerable.Range(0, _data.ColumnCount)];

    public void Dispose()
    {
        _highlighter?.Dispose();
        _highlighter = null;
        _find?.Dispose();
        _find = null;
        _blocks.Clear();
    }

    private Block Read(long start)
    {
        var block = new Block();
        if (_highlighter is { } highlighter)
        {
            foreach (var tint in highlighter.ReadRows(start, BlockRows))
            {
                if (tint.Color is { } color)
                {
                    block.Rows[tint.Row] = color;
                }
                foreach (var cell in tint.Cells)
                {
                    block.Cells[(tint.Row, cell.Column)] = cell.Color;
                }
            }
        }
        if (_find is { } find)
        {
            foreach (var found in find.InRows(start, BlockRows))
            {
                block.Matches.Add((found.Row, found.Column));
            }
        }
        return block;
    }

    private static Interop.PendingCell Pending(PendingCell cell) => new(
        cell.Kind switch
        {
            PendingKind.Null => Interop.PendingKind.Null,
            PendingKind.Default => Interop.PendingKind.Default,
            _ => Interop.PendingKind.Value,
        },
        cell.Text);

    private sealed class Block
    {
        public Dictionary<long, Interop.HighlightColor> Rows { get; } = [];

        public Dictionary<(long Row, int Column), Interop.HighlightColor> Cells { get; } = [];

        public HashSet<(long Row, int Column)> Matches { get; } = [];
    }
}
