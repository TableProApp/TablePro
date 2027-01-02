using Native = TablePro.Interop.Native;

namespace TablePro.Interop;

// A table tab's or a query result's rows as the save sees them: keyed by the primary key (ADR 0068). The editor holds
// the pending edits and undo; the app records edits by place, reads the overlay by place, and saves through here.
public sealed class TableEditor : IDisposable
{
    private readonly Native.TableEditor _editor;

    internal TableEditor(Native.TableEditor editor)
    {
        _editor = editor;
        Columns = [.. editor.Columns().Select(column => new EditColumn(
            column.Name,
            column.Editable,
            column.EditableInNewRow,
            Mapping.Edit(column.NewRow),
            column.Nullable,
            column.PrimaryKey,
            column.TakesEmpty,
            column.TakesDefault,
            Mapping.Kind(column.Kind),
            column.Labels,
            column.Multiple,
            column.NeedsOffset,
            column.TakesBytes))];
    }

    // Read again on each call, since a reconnect can make the connection read-only.
    public EditLock? Lock => _editor.Lock() is { } locked ? Mapping.Lock(locked) : null;

    // The page's own locks as well: a key the page holds that cannot be named exactly, or columns that changed.
    public EditLock? LockFor(ResultSet rows)
    {
        ArgumentNullException.ThrowIfNull(rows);
        return _editor.LockFor(rows.Handle) is { } locked ? Mapping.Lock(locked) : null;
    }

    public IReadOnlyList<EditColumn> Columns { get; }

    // The table a save writes; null while a query result is locked.
    public TableName? Table => _editor.Table() is { } table ? new TableName(table.Schema, table.Name) : null;

    // A row holding the server's text for a float, a time or money, or a value the driver could not decode, does not copy exactly.
    public bool CopiesExactly(ResultSet rows, long row)
    {
        ArgumentNullException.ThrowIfNull(rows);
        ArgumentOutOfRangeException.ThrowIfNegative(row);
        return CoreCall.Run(() => _editor.CopiesExactly(rows.Handle, checked((ulong)row)));
    }

    public EditStart GetEditStart(ResultSet rows, long row, int column)
    {
        ArgumentNullException.ThrowIfNull(rows);
        ArgumentOutOfRangeException.ThrowIfNegative(row);
        ArgumentOutOfRangeException.ThrowIfNegative(column);
        return CoreCall.Run(() => _editor.EditStart(rows.Handle, checked((ulong)row), checked((uint)column))) switch
        {
            Native.EditStart.Editable editable => new EditStart.Editable(editable.Text, editable.IsNull),
            _ => EditStart.Locked.Instance,
        };
    }

    // Null when the cell saves as typed; otherwise why not, with an edit.* code.
    public CoreError? Check(int column, CellEdit edit, bool newRow)
    {
        ArgumentOutOfRangeException.ThrowIfNegative(column);
        ArgumentNullException.ThrowIfNull(edit);
        try
        {
            CoreCall.Run(() =>
            {
                _editor.Check(checked((uint)column), Mapping.Edit(edit), newRow);
                return true;
            });
            return null;
        }
        catch (TableProException exception)
        {
            return exception.Error;
        }
    }

    // Records a cell the user committed. A data row is named by its primary key; a new row by its place after the data.
    // Throws a TableProException whose Code the app words when the text cannot be held.
    public EditSummary SetCell(ResultSet rows, long row, int column, CellEdit edit)
    {
        ArgumentNullException.ThrowIfNull(rows);
        ArgumentOutOfRangeException.ThrowIfNegative(row);
        ArgumentOutOfRangeException.ThrowIfNegative(column);
        ArgumentNullException.ThrowIfNull(edit);
        return Summary(CoreCall.Run(() =>
            _editor.SetCell(rows.Handle, checked((ulong)row), checked((uint)column), Mapping.Edit(edit))));
    }

    // A new row after the data rows, holding the server's value where it fills the column, else NULL.
    public EditSummary InsertRow() => Summary(CoreCall.Run(_editor.InsertRow));

    // Each row copied once, in the order given; a data row copies only where its value reads back exactly.
    public EditSummary DuplicateRows(ResultSet rows, IReadOnlyList<long> places)
    {
        ArgumentNullException.ThrowIfNull(rows);
        return Summary(CoreCall.Run(() => _editor.DuplicateRows(rows.Handle, Places(places))));
    }

    // A new row is dropped; a data row is marked for the save to delete, with its edits.
    public EditSummary DeleteRows(ResultSet rows, IReadOnlyList<long> places)
    {
        ArgumentNullException.ThrowIfNull(rows);
        return Summary(CoreCall.Run(() => _editor.DeleteRows(rows.Handle, Places(places))));
    }

    // Un-delete data rows marked for deletion.
    public EditSummary RestoreRows(ResultSet rows, IReadOnlyList<long> places)
    {
        ArgumentNullException.ThrowIfNull(rows);
        return Summary(CoreCall.Run(() => _editor.RestoreRows(rows.Handle, Places(places))));
    }

    public EditSummary Undo() => Summary(CoreCall.Run(_editor.Undo));

    public EditSummary Redo() => Summary(CoreCall.Run(_editor.Redo));

    public EditSummary Discard() => Summary(CoreCall.Run(_editor.Discard));

    public EditSummary Pending => Summary(CoreCall.Run(_editor.Pending));

    // The pending edits laid over `rows`, by place, so the grid draws them with no key of its own.
    public PendingOverlay Overlay(ResultSet rows)
    {
        ArgumentNullException.ThrowIfNull(rows);
        return Overlay(CoreCall.Run(() => _editor.Overlay(rows.Handle)));
    }

    // A pending binary value's first maxBytes and its whole length, by its place in the overlay; null for any other cell.
    public CellBytes? GetPendingBytes(ResultSet rows, long row, int column, long maxBytes)
    {
        ArgumentNullException.ThrowIfNull(rows);
        ArgumentOutOfRangeException.ThrowIfNegative(row);
        ArgumentOutOfRangeException.ThrowIfNegative(column);
        ArgumentOutOfRangeException.ThrowIfNegative(maxBytes);
        return CoreCall.Run(() =>
            _editor.PendingBytes(rows.Handle, checked((ulong)row), checked((uint)column), (ulong)maxBytes))
            is { } binary ? new CellBytes(binary.Bytes, Mapping.Count(binary.Length)) : null;
    }

    // The statements the save would run now, the Safe Mode gate and how many rows it deletes.
    public SavePreview Preview() => Preview(CoreCall.Run(_editor.Preview));

    // Saves the pending changes; the tracker settles on the outcome. Confirmed answers Safe Mode's question.
    public async Task<RowSaveOutcome> SaveAsync(ResultSet rows, bool confirmed, CancellationToken cancellationToken = default)
    {
        ArgumentNullException.ThrowIfNull(rows);
        var outcome = await CoreCall.RunAsync(token => _editor.Save(rows.Handle, confirmed, token), cancellationToken)
            .ConfigureAwait(false);
        return outcome switch
        {
            Native.RowSaveOutcome.Saved saved => new RowSaveOutcome.Saved(saved.Rows is { } count ? Mapping.Count(count) : null),
            Native.RowSaveOutcome.RolledBack rolledBack => new RowSaveOutcome.RolledBack(
                Mapping.Error(rolledBack.Error),
                rolledBack.Row is { } row ? checked((long)row) : null),
            Native.RowSaveOutcome.Unknown unknown => new RowSaveOutcome.Unknown(
                Mapping.Error(unknown.Error),
                unknown.Row is { } row ? checked((long)row) : null),
            _ => throw new InvalidOperationException("The core reported a save outcome this build does not know."),
        };
    }

    // places are grid rows, the set's data rows then the new rows; columns are result columns in the order the grid
    // shows them. Pending edits copy as the grid shows them. A copy of every row can stall a window, so the host calls
    // these off the UI thread.
    public GridCopy Copy(ResultSet rows, IReadOnlyList<long> places, IReadOnlyList<int> columns, GridCopyFormat format)
    {
        ArgumentNullException.ThrowIfNull(rows);
        ArgumentNullException.ThrowIfNull(columns);
        var native = Places(places);
        var picked = Mapping.ColumnIndices(columns);
        return Mapping.GridCopy(CoreCall.Run(() => _editor.Copy(rows.Handle, native, picked, Mapping.CopyFormat(format))));
    }

    // A table tab's table, or the one a query result traced to, which Copy as INSERT writes into.
    public bool CopiesInserts => _editor.CopiesInserts();

    // A new row's statement leaves out what the server fills.
    public GridCopy CopyAsInsert(ResultSet rows, IReadOnlyList<long> places, IReadOnlyList<int> columns)
    {
        ArgumentNullException.ThrowIfNull(rows);
        ArgumentNullException.ThrowIfNull(columns);
        var native = Places(places);
        var picked = Mapping.ColumnIndices(columns);
        return Mapping.GridCopy(CoreCall.Run(() => _editor.CopyAsInsert(rows.Handle, native, picked)));
    }

    public GridCopy CopyInClause(ResultSet rows, IReadOnlyList<long> places, int column)
    {
        ArgumentNullException.ThrowIfNull(rows);
        ArgumentOutOfRangeException.ThrowIfNegative(column);
        var native = Places(places);
        return Mapping.GridCopy(CoreCall.Run(() => _editor.CopyInClause(rows.Handle, native, checked((uint)column))));
    }

    // inOrder are result columns as the grid shows them, from the one the paste starts at; with atCell one value alone
    // is that cell's. A large paste takes a while to read, so the host calls this off the UI thread.
    public PasteRead ReadPaste(PasteSource source, IReadOnlyList<int> inOrder, bool atCell)
    {
        ArgumentNullException.ThrowIfNull(source);
        ArgumentNullException.ThrowIfNull(inOrder);
        Native.PasteSource native = source switch
        {
            PasteSource.Cells cells => new Native.PasteSource.Cells(cells.Json),
            PasteSource.Text text => new Native.PasteSource.Text(text.Value),
            _ => throw new ArgumentOutOfRangeException(nameof(source)),
        };
        var order = Mapping.ColumnIndices(inOrder);
        return Mapping.PasteRead(CoreCall.Run(() => _editor.ReadPaste(native, order, atCell)));
    }

    // The rows as new rows after the data, one undo step. Rows another editor read are refused with edit.paste_changed.
    public EditSummary InsertPasted(IPastedRows rows)
    {
        if (rows is not PastedRows pasted)
        {
            throw new ArgumentException("Only rows ReadPaste gave can be pasted.", nameof(rows));
        }

        return Summary(CoreCall.Run(() => _editor.InsertPasted(pasted.Handle)));
    }

    public void Dispose() => _editor.Dispose();

    private static ulong[] Places(IReadOnlyList<long> places)
    {
        ArgumentNullException.ThrowIfNull(places);
        return [.. places.Select(place => checked((ulong)place))];
    }

    private static EditSummary Summary(Native.PendingSummary summary) => new(
        checked((long)summary.PendingCount),
        checked((long)summary.AddedRows),
        summary.HasChanges,
        summary.CanUndo,
        summary.CanRedo,
        summary.OutcomeUnknown,
        summary.Saving);

    private static PendingOverlay Overlay(Native.GridOverlay overlay) => new(
        [.. overlay.Cells.Select(cell =>
            new OverlayCell(checked((long)cell.Row), checked((int)cell.Column), CellOf(cell.Cell)))],
        [.. overlay.ModifiedRows.Select(row => checked((long)row))],
        [.. overlay.DeletedRows.Select(row => checked((long)row))],
        [.. overlay.Drafts.Select(draft => (IReadOnlyList<PendingCell>)[.. draft.Cells.Select(CellOf)])]);

    private static PendingCell CellOf(Native.PendingCell cell) =>
        new(
            PendingKindOf(cell.Kind),
            cell.Text,
            cell.Float,
            cell.Toggle,
            Mapping.Storage(cell.Storage),
            cell.ByteLength is { } length ? Mapping.Count(length) : null);

    private static PendingKind PendingKindOf(Native.PendingKind kind) => kind switch
    {
        Native.PendingKind.Value => PendingKind.Value,
        Native.PendingKind.Null => PendingKind.Null,
        _ => PendingKind.Default,
    };

    private static SavePreview Preview(Native.SavePreview preview) => new(
        [.. preview.Statements.Select(statement => new PlannedStatement(statement.Sql, [.. statement.Values]))],
        Mapping.Gate(preview.Gate),
        checked((long)preview.Deletes),
        preview.IsEmpty);
}
