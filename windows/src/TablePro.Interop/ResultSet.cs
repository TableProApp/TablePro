using Native = TablePro.Interop.Native;

namespace TablePro.Interop;

public sealed record CellTextHead(string Text, bool Cut);

// Bytes is the value's start, Length the whole value's.
public sealed record CellBytes(ReadOnlyMemory<byte> Bytes, long Length);

// Held by the core and readable while its rows still arrive.
public sealed class ResultSet : IDisposable
{
    private readonly Native.ResultSet _set;

    internal ResultSet(Native.ResultSet set, int index)
    {
        _set = set;
        Index = index;
    }

    public int Index { get; }

    internal Native.ResultSet Handle => _set;

    public long RowCount => Mapping.Count(_set.RowCount());

    public bool IsFinished => _set.IsFinished();

    public long HeldBytes => Mapping.Count(_set.HeldBytes());

    public bool IsSpilled => _set.IsSpilled();

    // Moves the set's rows to a temporary file under cacheDir; reads bring them back without re-querying.
    public bool Spill(string cacheDir)
    {
        ArgumentException.ThrowIfNullOrEmpty(cacheDir);
        Utf8Text.RequirePath(cacheDir);
        return CoreCall.Run(() => _set.Spill(cacheDir));
    }

    public IReadOnlyList<ResultColumn> GetColumns() => [.. _set.Columns().Select(Mapping.ResultColumn)];

    // The whole value, for a detail pane or a copy. Null for SQL NULL.
    public string? GetCellText(long row, int column)
    {
        ArgumentOutOfRangeException.ThrowIfNegative(row);
        ArgumentOutOfRangeException.ThrowIfNegative(column);
        return CoreCall.Run(() => _set.CellText(checked((ulong)row), checked((uint)column)));
    }

    // The text a filter on the cell's column binds back to the very value stored; null for SQL NULL and for a value no
    // filter text reads back as, such as 'true' in a SQLite BOOLEAN column.
    public string? GetFilterText(long row, int column)
    {
        ArgumentOutOfRangeException.ThrowIfNegative(row);
        ArgumentOutOfRangeException.ThrowIfNegative(column);
        return CoreCall.Run(() => _set.FilterText(checked((ulong)row), checked((uint)column)));
    }

    // A value's start for a viewer, read without copying the rest: its text with line breaks kept, or a binary
    // value's hex. Null for SQL NULL.
    public CellTextHead? GetCellTextHead(long row, int column, int maxCharacters)
    {
        ArgumentOutOfRangeException.ThrowIfNegative(row);
        ArgumentOutOfRangeException.ThrowIfNegative(column);
        ArgumentOutOfRangeException.ThrowIfNegative(maxCharacters);
        return CoreCall.Run(() => _set.CellTextHead(checked((ulong)row), checked((uint)column), (uint)maxCharacters))
            is { } head ? new CellTextHead(head.Text, head.Cut) : null;
    }

    // A binary value's first maxBytes and its whole length. Null for SQL NULL or a value that is not binary.
    public CellBytes? GetCellBytes(long row, int column, long maxBytes)
    {
        ArgumentOutOfRangeException.ThrowIfNegative(row);
        ArgumentOutOfRangeException.ThrowIfNegative(column);
        ArgumentOutOfRangeException.ThrowIfNegative(maxBytes);
        return CoreCall.Run(() => _set.CellBytes(checked((ulong)row), checked((uint)column), (ulong)maxBytes))
            is { } binary ? new CellBytes(binary.Bytes, Mapping.Count(binary.Length)) : null;
    }

    // Each thread that reads windows opens its own.
    public ResultCursor OpenCursor() => new(_set.OpenCursor());

    // rows and columns are result indices in the order the grid shows them. A copy of every row can stall a window,
    // so the host calls this off the UI thread.
    public GridCopy Copy(IReadOnlyList<long> rows, IReadOnlyList<int> columns, GridCopyFormat format)
    {
        ArgumentNullException.ThrowIfNull(rows);
        ArgumentNullException.ThrowIfNull(columns);
        var nativeRows = Mapping.RowIndices(rows);
        var nativeColumns = Mapping.ColumnIndices(columns);
        return Mapping.GridCopy(CoreCall.Run(() => _set.Copy(nativeRows, nativeColumns, Mapping.CopyFormat(format))));
    }

    // The share sheet's columns as it starts them, from the first visibleColumns columns and the first maxRows rows:
    // what the detectors saw in each column's name and values.
    public async Task<IReadOnlyList<ShareColumnMasking>> GetShareMaskingAsync(int visibleColumns, long maxRows)
    {
        ArgumentOutOfRangeException.ThrowIfNegative(visibleColumns);
        ArgumentOutOfRangeException.ThrowIfNegative(maxRows);
        var limit = (uint)Math.Min(maxRows, uint.MaxValue);
        var columns = await CoreCall.RunAsync(() => _set.ShareMasking(checked((uint)visibleColumns), limit))
            .ConfigureAwait(false);
        return [.. columns.Select(Mapping.ColumnMasking)];
    }

    // What a share of maxRows with the sheet's choices sends, without building it: cheap enough for each choice.
    public async Task<ShareSummary> GetShareSummaryAsync(
        int visibleColumns, long maxRows, IReadOnlyList<ShareColumnChoice> columns)
    {
        ArgumentOutOfRangeException.ThrowIfNegative(visibleColumns);
        ArgumentOutOfRangeException.ThrowIfNegative(maxRows);
        ArgumentNullException.ThrowIfNull(columns);
        var limit = (uint)Math.Min(maxRows, uint.MaxValue);
        Native.ShareColumnChoice[] choices = [.. columns.Select(Mapping.Choice)];
        var summary = await CoreCall.RunAsync(
                () => _set.ShareSummary(checked((uint)visibleColumns), limit, choices))
            .ConfigureAwait(false);
        return Mapping.Summary(summary);
    }

    // The rows a share of maxRows with the sheet's choices sends, as a finished set: removed columns left out and
    // every value masked as the link's, so the preview shows a Stable Hash the core computed.
    public async Task<ResultSet> GetSharePreviewAsync(
        int visibleColumns, long maxRows, IReadOnlyList<ShareColumnChoice> columns)
    {
        ArgumentOutOfRangeException.ThrowIfNegative(visibleColumns);
        ArgumentOutOfRangeException.ThrowIfNegative(maxRows);
        ArgumentNullException.ThrowIfNull(columns);
        var limit = (uint)Math.Min(maxRows, uint.MaxValue);
        Native.ShareColumnChoice[] choices = [.. columns.Select(Mapping.Choice)];
        var preview = await CoreCall.RunAsync(
                () => _set.SharePreview(checked((uint)visibleColumns), limit, choices))
            .ConfigureAwait(false);
        return new ResultSet(preview, Index);
    }

    // For a statement that cannot run again: a new set over the rows held, sorted stably; this one keeps its order.
    public async Task<ResultSet> SortedAsync(
        int column, bool ascending, CancellationToken cancellationToken = default)
    {
        ArgumentOutOfRangeException.ThrowIfNegative(column);
        var sorted = await CoreCall.RunAsync(
                token => _set.Sorted(checked((uint)column), ascending, token),
                cancellationToken)
            .ConfigureAwait(false);
        return new ResultSet(sorted, Index);
    }

    // Every row held, not only those on screen, with the overlay's pending values in place of the stored ones and its
    // new rows after the data rows. columns are the set's columns in the order the grid shows them, hidden ones left
    // out. A value with no text of its own (NULL, a blob, an unreadable value) never matches.
    public Task<GridFind> FindAsync(
        string query, IReadOnlyList<int> columns, PendingOverlay overlay, CancellationToken cancellationToken = default) =>
        FindAsync(query, columns, overlay, GridDateFormat.Iso, cancellationToken);

    // A date matches as a grid lays it out in dateFormat.
    public async Task<GridFind> FindAsync(
        string query,
        IReadOnlyList<int> columns,
        PendingOverlay overlay,
        GridDateFormat dateFormat,
        CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(query);
        ArgumentNullException.ThrowIfNull(columns);
        ArgumentNullException.ThrowIfNull(overlay);
        uint[] shown = [.. columns.Select(column => checked((uint)column))];
        var native = Mapping.Overlay(overlay);
        var format = Mapping.DateFormat(dateFormat);
        var found = await CoreCall.RunAsync(token => _set.Find(query, shown, native, format, token), cancellationToken)
            .ConfigureAwait(false);
        return new GridFind(found);
    }

    // The rules compiled against the set's columns; a rule naming a column the set lacks colours nothing.
    public GridHighlighter Highlighter(IReadOnlyList<HighlightRule> rules)
    {
        ArgumentNullException.ThrowIfNull(rules);
        Native.HighlightRuleRecord[] records = [.. rules.Select(Mapping.Rule)];
        return new GridHighlighter(CoreCall.Run(() => _set.Highlighter(records)));
    }

    public void Dispose() => _set.Dispose();
}
