using System.Collections.Concurrent;
using TablePro.Interop;
using Grid = TablePro.DataGrid.Model;

namespace TablePro.App.Model;

// One set's pending edits, backed by the core editor (ADR 0068). The editor holds the state, keyed by primary key, so
// edits survive sort, filter and paging; this keeps the latest summary for the view and builds the grid overlay.
public sealed class TableEdits
{
    private readonly ITableEditor _editor;
    private ResultSet? _source;
    private EditSummary _summary;
    private Grid.GridEdits? _snapshot;
    private const string HexPrefix = "0x";

    // Every cell, and every column of a row, in _touched.
    private const int All = -1;

    // How often each cell was written, for a read on the pool that must not take the next value for the one it was
    // asked for. Counted before the editor changes, so a read that sees the new value sees the count too.
    private readonly ConcurrentDictionary<(int Row, int Column), long> _touched = new();

    private Dictionary<(int Row, int Column), long> _byteLengths = [];

    public TableEdits(ITableEditor editor, ResultSet? source, int dataRows)
    {
        ArgumentNullException.ThrowIfNull(editor);
        ArgumentOutOfRangeException.ThrowIfNegative(dataRows);
        _editor = editor;
        _source = source;
        DataRows = dataRows;
        _summary = editor.Pending;
    }

    public event EventHandler? Changed;

    public IReadOnlyList<EditColumn> Columns => _editor.Columns;

    public int DataRows { get; private set; }

    public int AddedRows => checked((int)_summary.AddedRows);

    public int RowCount => DataRows + AddedRows;

    public bool HasChanges => _summary.HasChanges;

    public bool CanUndo => _summary.CanUndo;

    public bool CanRedo => _summary.CanRedo;

    public bool OutcomeUnknown => _summary.OutcomeUnknown;

    // Moves on every change, so work begun on the rows' places can tell whether they still name the same rows.
    public long Version { get; private set; }

    public bool IsAdded(int row) => row >= DataRows && row < RowCount;

    public bool IsDeleted(int row) => Snapshot().IsDeleted(row);

    // What the pending binary values hold in all, files loaded into cells among them.
    public long PendingByteCount
    {
        get
        {
            _ = Snapshot();
            return _byteLengths.Values.Sum();
        }
    }

    // A new row's cell, or one with a pending edit, without reading what it holds.
    public bool IsEdited(int row, int column) =>
        IsAdded(row) || (!IsDeleted(row) && Snapshot().TryGetCell(row, column, out _));

    // A pending binary value's first maxBytes and its whole length; null for a cell with none.
    public CellBytes? GetBytes(int row, int column, long maxBytes)
    {
        _ = Snapshot();
        return _byteLengths.ContainsKey((row, column)) ? _editor.GetPendingBytes(_source, row, column, maxBytes) : null;
    }

    // Taken on the UI thread as a copy is; the read runs on the pool, since a value can be large.
    public Func<CellBytes?>? ReadBytes(int row, int column)
    {
        _ = Snapshot();
        var (editor, source) = (_editor, _source);
        return _byteLengths.TryGetValue((row, column), out var length)
            ? () => editor.GetPendingBytes(source, row, column, length)
            : null;
    }

    // The pending edit on a cell, or null when it shows what was read, for the cell editor's start text. A binary value
    // comes whole, so a caller that shows a part of it asks GetBytes.
    public CellEdit? GetCell(int row, int column)
    {
        if (GetBytes(row, column, long.MaxValue) is { } binary)
        {
            return new CellEdit.Bytes(binary.Bytes);
        }

        if (IsAdded(row))
        {
            var added = row - DataRows;
            return added < Snapshot().AddedRows ? Edit(Snapshot().GetAddedCell(added, column)) : null;
        }

        return !Snapshot().IsDeleted(row) && Snapshot().TryGetCell(row, column, out var cell) ? Edit(cell) : null;
    }

    // Null on success; otherwise why the text would not save, with an edit.* code the app words.
    public CoreError? SetCell(int row, int column, CellEdit edit)
    {
        ArgumentNullException.ThrowIfNull(edit);
        try
        {
            Record(Change([(row, column)], () => _editor.SetCell(_source, row, column, edit)));
            return null;
        }
        catch (TableProException exception)
        {
            return exception.Error;
        }
    }

    public int AddRow()
    {
        Record(_editor.InsertRow());
        return RowCount - 1;
    }

    // Each row copied once; returns the last new row, or -1 when none was copied.
    public int DuplicateRows(IReadOnlyList<int> rows)
    {
        ArgumentNullException.ThrowIfNull(rows);
        var before = AddedRows;
        Record(_editor.DuplicateRows(_source, Places(rows)));
        return AddedRows > before ? RowCount - 1 : -1;
    }

    public void DeleteRows(IEnumerable<int> rows)
    {
        ArgumentNullException.ThrowIfNull(rows);
        int[] picked = [.. rows];
        // The new rows after a deleted one move up.
        (int, int)[] touched = picked.Any(IsAdded) ? [(All, All)] : [.. picked.Select(row => (row, All))];
        Record(Change(touched, () => _editor.DeleteRows(_source, Places(picked))));
    }

    public void RestoreRows(IEnumerable<int> rows)
    {
        ArgumentNullException.ThrowIfNull(rows);
        int[] picked = [.. rows];
        Record(Change([.. picked.Select(row => (row, All))], () => _editor.RestoreRows(_source, Places(picked))));
    }

    public void Discard() => Record(Change([(All, All)], _editor.Discard));

    public EditSummary Undo()
    {
        Record(Change([(All, All)], _editor.Undo));
        return _summary;
    }

    public EditSummary Redo()
    {
        Record(Change([(All, All)], _editor.Redo));
        return _summary;
    }

    // The set shown changed (a sort re-ran, a page turned); the edits stay, keyed by the primary key.
    public void Rebind(ResultSet? source, int dataRows)
    {
        ArgumentOutOfRangeException.ThrowIfNegative(dataRows);
        Count([(All, All)], 1);
        _source = source;
        DataRows = dataRows;
        _summary = _editor.Pending;
        _snapshot = null;
        Version++;
        Changed?.Invoke(this, EventArgs.Empty);
    }

    // The same object until the next change, so the grid swaps its edits only when something moved.
    public Grid.GridEdits Snapshot() => _snapshot ??= Build(_editor.Overlay(_source));

    // The pending edits by place, which the session file serializes for recovery.
    public PendingOverlay Overlay() => _editor.Overlay(_source);

    public SavePreview Preview() => _editor.Preview();

    public bool CopiesInserts => _editor.CopiesInserts;

    // Taken on the UI thread with the set the rows are places of; the work runs on the pool, as a large copy takes a while.
    public Func<GridCopy> Copy(IReadOnlyList<int> rows, IReadOnlyList<int> columns, GridCopyFormat format)
    {
        var (editor, source, places, picked) = Take(rows, columns);
        return () => editor.Copy(source, places, picked, format);
    }

    public Func<GridCopy> CopyAsInsert(IReadOnlyList<int> rows, IReadOnlyList<int> columns)
    {
        var (editor, source, places, picked) = Take(rows, columns);
        return () => editor.CopyAsInsert(source, places, picked);
    }

    public Func<GridCopy> CopyInClause(IReadOnlyList<int> rows, int column)
    {
        var (editor, source, places, _) = Take(rows, []);
        return () => editor.CopyInClause(source, places, column);
    }

    public Task<PasteRead> ReadPasteAsync(PasteSource source, IReadOnlyList<int> inOrder, bool atCell)
    {
        ArgumentNullException.ThrowIfNull(source);
        ArgumentNullException.ThrowIfNull(inOrder);
        var editor = _editor;
        int[] order = [.. inOrder];
        return Task.Run(() => editor.ReadPaste(source, order, atCell));
    }

    // The first of the new rows, which follow every row there was.
    public int InsertPasted(IPastedRows rows)
    {
        var first = RowCount;
        Record(_editor.InsertPasted(rows));
        return first;
    }

    public async Task<RowSaveOutcome> SaveAsync(bool confirmed, CancellationToken cancellationToken)
    {
        var outcome = await _editor.SaveAsync(_source, confirmed, cancellationToken).ConfigureAwait(true);
        // The editor settled the tracker: a commit dropped the saved rows, an unknown outcome refuses the next save.
        Record(_editor.Pending);
        return outcome;
    }

    private EditSummary Change((int Row, int Column)[] touched, Func<EditSummary> change)
    {
        Count(touched, 1);
        try
        {
            return change();
        }
        catch
        {
            // Nothing changed, and the grid goes on reading the edits it has.
            Count(touched, -1);
            throw;
        }
    }

    private void Count((int Row, int Column)[] touched, int by)
    {
        foreach (var place in touched)
        {
            _touched.AddOrUpdate(place, by, (_, count) => count + by);
        }
    }

    private long TouchedAt(int row, int column) =>
        _touched.GetValueOrDefault((All, All)) + _touched.GetValueOrDefault((row, All))
        + _touched.GetValueOrDefault((row, column));

    private void Record(EditSummary summary)
    {
        _summary = summary;
        _snapshot = null;
        Version++;
        Changed?.Invoke(this, EventArgs.Empty);
    }

    private static long[] Places(IEnumerable<int> rows) => [.. rows.Select(row => (long)row)];

    private (ITableEditor Editor, ResultSet? Source, long[] Places, int[] Columns) Take(
        IReadOnlyList<int> rows, IReadOnlyList<int> columns)
    {
        ArgumentNullException.ThrowIfNull(rows);
        ArgumentNullException.ThrowIfNull(columns);
        return (_editor, _source, Places(rows), [.. columns]);
    }

    private Grid.GridEdits Build(PendingOverlay overlay)
    {
        _byteLengths = [];
        Grid.PendingCell Held(int row, int column, PendingCell cell)
        {
            if (cell.ByteLength is { } length)
            {
                _byteLengths[(row, column)] = length;
            }

            return new(Kind(cell.Kind), cell.Text, WholeOf(row, column, cell), cell.ByteLength);
        }

        var cells = new Dictionary<(int Row, int Column), Grid.PendingCell>();
        foreach (var cell in overlay.Cells)
        {
            var row = checked((int)cell.Row);
            cells[(row, cell.Column)] = Held(row, cell.Column, cell.Cell);
        }

        var deleted = new HashSet<int>(overlay.DeletedRows.Select(row => checked((int)row)));
        var added = overlay.Drafts
            .Select((draft, index) => (IReadOnlyList<Grid.PendingCell>)
                [.. draft.Select((cell, column) => Held(DataRows + index, column, cell))])
            .ToList();
        return new Grid.GridEdits(cells, deleted, added);
    }

    // The rest of a long binary value, which the overlay carries the start of.
    private Func<string>? WholeOf(int row, int column, PendingCell cell)
    {
        if (cell.ByteLength is not { } length || cell.Text.Length >= HexPrefix.Length + (2 * length))
        {
            return null;
        }

        var (editor, source, touched) = (_editor, _source, TouchedAt(row, column));
        // A save that lands drops the new rows it wrote, which moves the others up before this hears of it.
        long added = IsAdded(row) ? AddedRows : 0;
        return () =>
        {
            CellBytes? binary;
            try
            {
                binary = editor.GetPendingBytes(source, row, column, length);
                if (added > 0 && editor.Pending.AddedRows < added)
                {
                    binary = null;
                }
            }
            catch (Exception error) when (error is ObjectDisposedException or TableProException)
            {
                throw new Grid.PendingValueChangedException(error);
            }

            return binary is not null && binary.Length == length && TouchedAt(row, column) == touched
                ? HexPrefix + Convert.ToHexStringLower(binary.Bytes.Span)
                : throw new Grid.PendingValueChangedException();
        };
    }

    private static Grid.PendingKind Kind(PendingKind kind) => kind switch
    {
        PendingKind.Null => Grid.PendingKind.Null,
        PendingKind.Default => Grid.PendingKind.Default,
        _ => Grid.PendingKind.Value,
    };

    private static CellEdit Edit(Grid.PendingCell cell) => cell.Kind switch
    {
        Grid.PendingKind.Null => CellEdit.Null.Instance,
        Grid.PendingKind.Default => CellEdit.ServerDefault.Instance,
        _ => new CellEdit.Text(cell.Text),
    };
}
