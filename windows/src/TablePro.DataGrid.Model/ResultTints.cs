using Interop = TablePro.Interop;

namespace TablePro.DataGrid.Model;

// A result grid's highlight rules and find marks, read from the core a block of rows at a time off the drawing thread,
// since a rule reads whole values and a block can hold megabytes of them.
public sealed class ResultTints : IGridTints, IDisposable
{
    private const int BlockRows = 64;
    private const int KeptBlocks = 256;

    private readonly IGridData _data;
    private readonly Dictionary<long, Block> _blocks = [];
    private readonly Dictionary<long, Task> _reading = [];
    private Interop.GridHighlighter? _highlighter;
    private Interop.GridFind? _find;
    private Interop.FoundCell? _current;
    private int _generation;
    private bool _disposed;

    public ResultTints(IGridData data)
    {
        ArgumentNullException.ThrowIfNull(data);
        _data = data;
    }

    // A block the grid asked for landed; raised on the thread that asked, so the host redraws its rows.
    public event EventHandler? BlocksRead;

    public Interop.GridFind? Find => _find;

    // A rule or a find has something to draw.
    public bool IsActive => _highlighter is not null || _find is not null;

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
        Stale();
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
        Stale();
    }

    public void SetCurrent(Interop.FoundCell? current) => _current = _find is null ? null : current;

    // The edits the grid draws changed: what the rules read moved.
    public void Refresh()
    {
        _highlighter?.SetOverlay(Overlay());
        Stale();
    }

    // Rows drawn keep their tints as more arrive, so nothing draws again; each block is read anew the next time it draws.
    public void RowsArrived()
    {
        _highlighter?.SetOverlay(Overlay());
        Stale();
    }

    // A block not read yet draws no tint, and one read before the last change draws as it was, until its read lands.
    public GridTint TintOf(int row, int column) => Tint(row, column, read: true);

    public GridTint KnownTintOf(int row, int column) => Tint(row, column, read: false);

    private GridTint Tint(int row, int column, bool read)
    {
        if ((_highlighter is null && _find is null) || row < 0 || column < 0 || column >= _data.ColumnCount)
        {
            return default;
        }
        var dataColumn = _data is EditedGridData edited ? edited.DataColumn(column) : column;
        var start = row / BlockRows * (long)BlockRows;
        var current = _current is { } at && at.Row == row && at.Column == dataColumn;
        _blocks.TryGetValue(start, out var block);
        if (read && (block is null || block.Generation != _generation))
        {
            ReadLater(start);
        }
        if (block is null)
        {
            return new GridTint(null, current ? FindMark.Current : FindMark.None);
        }
        var find = current ? FindMark.Current
            : block.Matches.Contains((row, dataColumn)) ? FindMark.Match : FindMark.None;
        Interop.HighlightColor? highlight = block.Cells.TryGetValue((row, dataColumn), out var cell)
            ? cell
            : block.Rows.TryGetValue(row, out var color) ? color : null;
        return new GridTint(highlight, find);
    }

    // Every read the grid asked for so far, landed.
    public Task WhenReadAsync() => Task.WhenAll([.. _reading.Values]);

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
        _disposed = true;
        _highlighter?.Dispose();
        _highlighter = null;
        _find?.Dispose();
        _find = null;
        Stale();
        _blocks.Clear();
    }

    private void Stale()
    {
        _generation++;
        _reading.Clear();
    }

    private void ReadLater(long start)
    {
        if (_disposed || _reading.ContainsKey(start))
        {
            return;
        }
        _reading[start] = ReadAsync(start, _generation, _highlighter, _find);
    }

    private async Task ReadAsync(long start, int generation, Interop.GridHighlighter? highlighter, Interop.GridFind? find)
    {
        Block? block;
        try
        {
            block = await Task.Run(() => Read(start, generation, highlighter, find)).ConfigureAwait(true);
        }
        // The highlighter or the find it read was let go for a newer one, whose own read follows.
        catch (ObjectDisposedException)
        {
            return;
        }
        catch (Interop.TableProException)
        {
            return;
        }
        // A read a change outdated still lands where the block has nothing newer, so its rows draw again and ask anew.
        if (_disposed || (_blocks.TryGetValue(start, out var kept) && kept.Generation >= generation))
        {
            return;
        }
        // A landed read stays listed until the next change, so the block is not asked for twice; past the cap the blocks
        // and their landed reads go together, so a block asked for again is read again.
        if (_blocks.Count >= KeptBlocks && !_blocks.ContainsKey(start))
        {
            _blocks.Clear();
            foreach (var landed in _reading.Where(pair => pair.Value.IsCompleted).Select(pair => pair.Key).ToList())
            {
                _reading.Remove(landed);
            }
        }
        _blocks[start] = block;
        BlocksRead?.Invoke(this, EventArgs.Empty);
    }

    private static Block Read(
        long start, int generation, Interop.GridHighlighter? highlighter, Interop.GridFind? find)
    {
        var block = new Block(generation);
        if (highlighter is not null)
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
        if (find is not null)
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
        cell.Text,
        ByteLength: cell.ByteLength);

    private sealed class Block(int generation)
    {
        public int Generation { get; } = generation;

        public Dictionary<long, Interop.HighlightColor> Rows { get; } = [];

        public Dictionary<(long Row, int Column), Interop.HighlightColor> Cells { get; } = [];

        public HashSet<(long Row, int Column)> Matches { get; } = [];
    }
}
