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
    private Dictionary<(int Row, int Column), PendingCell>? _binaryCells;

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

    // The pending edit on a cell, or null when it shows what was read, for the cell editor's start text.
    public CellEdit? GetCell(int row, int column)
    {
        _ = Snapshot();
        if (_binaryCells is { } binary
            && binary.TryGetValue((row, column), out var raw)
            && SavedCell.TryHexBytes(raw.Text) is { } bytes)
        {
            return new CellEdit.Bytes(bytes);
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
            Record(_editor.SetCell(_source, row, column, edit));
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
        Record(_editor.DeleteRows(_source, Places(rows)));
    }

    public void RestoreRows(IEnumerable<int> rows)
    {
        ArgumentNullException.ThrowIfNull(rows);
        Record(_editor.RestoreRows(_source, Places(rows)));
    }

    public void Discard() => Record(_editor.Discard());

    public EditSummary Undo()
    {
        Record(_editor.Undo());
        return _summary;
    }

    public EditSummary Redo()
    {
        Record(_editor.Redo());
        return _summary;
    }

    // The set shown changed (a sort re-ran, a page turned); the edits stay, keyed by the primary key.
    public void Rebind(ResultSet? source, int dataRows)
    {
        ArgumentOutOfRangeException.ThrowIfNegative(dataRows);
        _source = source;
        DataRows = dataRows;
        _summary = _editor.Pending;
        _snapshot = null;
        _binaryCells = null;
        Version++;
        Changed?.Invoke(this, EventArgs.Empty);
    }

    // The same object until the next change, so the grid swaps its edits only when something moved.
    public Grid.GridEdits Snapshot() => _snapshot ??= Build(_editor.Overlay(_source), out _binaryCells);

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

    private void Record(EditSummary summary)
    {
        _summary = summary;
        _snapshot = null;
        _binaryCells = null;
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

    private Grid.GridEdits Build(PendingOverlay overlay, out Dictionary<(int Row, int Column), PendingCell>? binary)
    {
        var cells = new Dictionary<(int Row, int Column), Grid.PendingCell>();
        binary = null;
        foreach (var cell in overlay.Cells)
        {
            var key = (checked((int)cell.Row), cell.Column);
            cells[key] = Pending(cell.Cell);
            if (cell.Cell.Bytes)
            {
                (binary ??= [])[key] = cell.Cell;
            }
        }

        var deleted = new HashSet<int>(overlay.DeletedRows.Select(row => checked((int)row)));
        var added = new List<IReadOnlyList<Grid.PendingCell>>(overlay.Drafts.Count);
        for (var draftIndex = 0; draftIndex < overlay.Drafts.Count; draftIndex++)
        {
            var draft = overlay.Drafts[draftIndex];
            var rowCells = new List<Grid.PendingCell>(draft.Count);
            for (var column = 0; column < draft.Count; column++)
            {
                var cell = draft[column];
                rowCells.Add(Pending(cell));
                if (cell.Bytes)
                {
                    (binary ??= [])[(DataRows + draftIndex, column)] = cell;
                }
            }

            added.Add(rowCells);
        }

        return new Grid.GridEdits(cells, deleted, added);
    }

    private static Grid.PendingCell Pending(PendingCell cell) => new(Kind(cell.Kind), cell.Text);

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
