using TablePro.Interop;

namespace TablePro.App.Model;

// The cell a picker was opened for, known by its row's key so a page read meanwhile can move it. Key is null for a new
// row and for one whose key cannot be read, which only the page it opened on still holds.
public sealed record PickedCell
{
    internal PickedCell(ITabRun? page, int row, string column, bool isNew, string? key)
    {
        Page = page;
        Row = row;
        Column = column;
        IsNew = isNew;
        Key = key;
    }

    internal ITabRun? Page { get; }

    internal int Row { get; }

    internal string Column { get; }

    internal bool IsNew { get; }

    internal string? Key { get; }
}

// Picking a foreign key cell's value from the rows of the table it points at.
public sealed partial class TableTab
{
    // Null for a cell whose column no single foreign key fills by itself, which keeps its own editor.
    public ForeignKeyPicker? OpenForeignKeyPicker(int row, int column, string text)
    {
        ArgumentNullException.ThrowIfNull(text);
        if (_keys is not { } keys || IsRunning || IsSaving || _work.IsClosed
            || column < 0 || column >= _results.Columns.Count)
        {
            return null;
        }

        ForeignKeyTarget? target;
        try
        {
            target = keys.SingleColumnTarget(_results.Columns[column].Name);
        }
        catch (TableProException)
        {
            return null;
        }

        if (target is null)
        {
            return null;
        }

        return new ForeignKeyPicker(
            target,
            IsNull(row, column) ? null : text,
            _referenceLabels?.Recall(target.RefTable),
            (term, labels, token) => LookUpAsync(target.Column, term, labels, token),
            labels => _referenceLabels?.Remember(target.RefTable, labels));
    }

    public PickedCell? CellAt(int row, int column)
    {
        if (Edits is not { } edits || column < 0 || column >= edits.Columns.Count || row < 0 || row >= edits.RowCount)
        {
            return null;
        }

        var isNew = edits.IsAdded(row);
        var key = isNew || _tableEditor is not { } editor
            ? null
            : RowKeys.At(editor.Columns, row, (at, first, count) => editor.GetStoredValues(_editsRows, at, first, count));
        return new PickedCell(_run, row, edits.Columns[column].Name, isNew, key);
    }

    // Writes to the cell the picker was opened for wherever its row is now, after a page read that is still on its way.
    public async Task<EditRefusal?> CommitPickAsync(PickedCell cell, CellEdit edit)
    {
        ArgumentNullException.ThrowIfNull(cell);
        ArgumentNullException.ThrowIfNull(edit);
        while (!_loading.IsCompleted)
        {
            await _loading.ConfigureAwait(true);
        }

        return Find(cell) is var (row, column) ? CommitEdit(row, column, edit) : EditRefusal.RowGone.Instance;
    }

    private (int Row, int Column)? Find(PickedCell cell)
    {
        if (_work.IsClosed || Edits is not { } edits)
        {
            return null;
        }

        var column = edits.Columns.ToList().FindIndex(shown => shown.Name == cell.Column);
        if (column < 0)
        {
            return null;
        }

        if (ReferenceEquals(cell.Page, _run))
        {
            return cell.Row < edits.RowCount && edits.IsAdded(cell.Row) == cell.IsNew ? (cell.Row, column) : null;
        }

        if (cell.Key is not { } key
            || _tableEditor is not { } editor
            || edits.DataRows > MostKeyedRows
            || Keys(editor, _editsRows, edits.DataRows) is not { } keys
            || !RowKeys.Index(keys).TryGetValue(key, out var row)
            || row == RowKeys.Shared)
        {
            return null;
        }

        return (row, column);
    }

    private bool IsNull(int row, int column)
    {
        if (Edits is not { } edits)
        {
            return false;
        }

        if (edits.GetCell(row, column) is { } pending)
        {
            return pending is CellEdit.Null;
        }

        return !edits.IsAdded(row)
            && _tableEditor?.GetEditStart(_editsRows, row, column) is EditStart.Editable { IsNull: true };
    }

    private async Task<ForeignKeyLookupResult> LookUpAsync(
        string column, string term, IReadOnlyList<string>? labels, CancellationToken cancellationToken)
    {
        // A refresh reads the keys again, and until then none can be asked with: the picker offers another try.
        if (_keys is not { } keys || _work.IsClosed)
        {
            throw new OperationCanceledException(cancellationToken);
        }

        return await _session.LookupForeignKeyAsync(keys, column, term, labels, cancellationToken).ConfigureAwait(true);
    }
}
