using TablePro.Interop;

namespace TablePro.App.Model;

// What was typed per row of one set and the editor that records and saves it: a table tab's page, a query tab's result.
internal sealed class EditedRows(ITableEditor editor, TableEdits edits, ResultSet? source)
{
    // The refusals the core makes before it sends anything, so a save after one cannot write twice.
    private static readonly HashSet<string> NothingSent = new(StringComparer.Ordinal)
    {
        "edit.not_confirmed",
        "edit.safe_mode_changed",
        "edit.not_as_planned",
        "edit.read_only_connection",
        "ffi.not_connected",
        "edit.reject.outcome_unknown",
        "edit.reject.already_saving",
        "edit.reject.columns_not_read",
        "edit.reject.build",
        "edit.reject.columns_changed",
        "edit.reject.key_changed",
    };

    public ITableEditor Editor => editor;

    public TableEdits Edits => edits;

    // The set the edits name rows of, which the core reads each key and stored value from.
    public ResultSet? Source => source;

    // A new row's editor opens on the first column the server does not fill.
    public static int FirstColumnToFill(IReadOnlyList<EditColumn> columns)
    {
        ArgumentNullException.ThrowIfNull(columns);
        for (var column = 0; column < columns.Count; column++)
        {
            if (columns[column] is { EditableInNewRow: true, NewRow: not CellEdit.ServerDefault })
            {
                return column;
            }
        }

        return 0;
    }

    public static EditRefusal? CellRefusal(TableEdits edits, int row, int column)
    {
        ArgumentNullException.ThrowIfNull(edits);
        if (row < 0 || row >= edits.RowCount || column < 0 || column >= edits.Columns.Count)
        {
            return EditRefusal.CellLocked.Instance;
        }

        if (edits.IsDeleted(row))
        {
            return EditRefusal.RowDeleted.Instance;
        }

        // A saved row's key stays as it is; a new row leaves to the server what it fills.
        var info = edits.Columns[column];
        return (edits.IsAdded(row) ? info.EditableInNewRow : info.Editable) ? null : EditRefusal.CellLocked.Instance;
    }

    // As the core says the column takes each; in a new row, Default is where the server fills the column. A binary
    // column has no text, so it takes NULL and its default and no empty one.
    public static bool CanSetValue(TableEdits edits, int row, int column, CellValueKind kind)
    {
        var typed = CellRefusal(edits, row, column) is null;
        if (!typed && !CanSetBytes(edits, row, column))
        {
            return false;
        }

        var info = edits.Columns[column];
        return kind switch
        {
            CellValueKind.Empty => typed && info.TakesEmpty,
            CellValueKind.Null => info.Nullable,
            _ => edits.IsAdded(row) ? info.NewRow is CellEdit.ServerDefault : info.TakesDefault,
        };
    }

    // Binary columns stay locked for plain text editors; only a file load edits them through CellEdit.Bytes.
    public static bool CanSetBytes(TableEdits edits, int row, int column)
    {
        ArgumentNullException.ThrowIfNull(edits);
        if (row < 0 || row >= edits.RowCount || column < 0 || column >= edits.Columns.Count || edits.IsDeleted(row))
        {
            return false;
        }

        var info = edits.Columns[column];
        return info.TakesBytes && (edits.IsAdded(row) || !info.PrimaryKey);
    }

    // What a cell takes back from the session file: what can be typed there, and in a binary one what a file or Set
    // value left.
    public static bool TakesBack(TableEdits edits, int row, int column, CellEdit edit) =>
        CellRefusal(edits, row, column) is null || TakesWithoutText(edits, row, column, edit);

    private static bool TakesWithoutText(TableEdits edits, int row, int column, CellEdit edit) =>
        edit is CellEdit.Bytes or CellEdit.Null or CellEdit.ServerDefault && CanSetBytes(edits, row, column);

    // The grid row the save stopped at, as the core named it, clamped into the page.
    public static int? RowOf(long? row) =>
        row is { } value && value >= 0 && value <= int.MaxValue ? checked((int)value) : null;

    // The text a cell's editor opens with: the pending edit, else the whole stored value, never the grid's cut text.
    public EditRefusal? StartEdit(int row, int column, out string text)
    {
        text = string.Empty;
        if (CellRefusal(edits, row, column) is { } cell)
        {
            return cell;
        }

        if (edits.GetCell(row, column) is { } pending)
        {
            text = pending is CellEdit.Text typed ? typed.Value : string.Empty;
            return null;
        }

        if (ReadStored(row, column, out var stored) is { } unreadable)
        {
            return unreadable;
        }

        text = stored ?? string.Empty;
        return null;
    }

    // Read as the save will read it, so a cell the user leaves says why it would not save.
    public EditRefusal? CommitEdit(int row, int column, CellEdit edit)
    {
        ArgumentNullException.ThrowIfNull(edit);
        return CellRefusal(edits, row, column) ?? Apply(row, column, edit);
    }

    // One value pasted into a cell is an edit as if typed there; a NULL is one as Set value puts it.
    public EditRefusal? PasteValue(int row, int column, string? text) =>
        CellRefusal(edits, row, column)
        ?? Apply(row, column, text is null ? CellEdit.Null.Instance : new CellEdit.Text(text));

    public EditRefusal? SetValue(int row, int column, CellValueKind kind)
    {
        if (!CanSetValue(edits, row, column, kind))
        {
            return EditRefusal.CellLocked.Instance;
        }

        CellEdit edit = kind switch
        {
            CellValueKind.Empty => new CellEdit.Text(string.Empty),
            CellValueKind.Null => CellEdit.Null.Instance,
            _ => CellEdit.ServerDefault.Instance,
        };
        return Apply(row, column, edit);
    }

    public EditRefusal? SetBytes(int row, int column, ReadOnlyMemory<byte> bytes) =>
        CanSetBytes(edits, row, column)
            ? Apply(row, column, new CellEdit.Bytes(bytes))
            : EditRefusal.CellLocked.Instance;

    // The core refuses every row picked when one's key or value cannot be read back exactly, so none is half copied.
    public EditRefusal? DuplicateRows(IReadOnlyList<int> rows, out int last)
    {
        ArgumentNullException.ThrowIfNull(rows);
        last = -1;
        try
        {
            last = edits.DuplicateRows(rows);
            return null;
        }
        catch (TableProException exception) when (exception.Code == "edit.not_copyable")
        {
            return EditRefusal.NotCopyable.Instance;
        }
        catch (TableProException exception)
        {
            return new EditRefusal.Invalid(exception.Error);
        }
    }

    // A row whose key cannot be read back exactly cannot be named by the save, so the core refuses every row picked.
    public EditRefusal? DeleteRows(IReadOnlyList<int> rows)
    {
        ArgumentNullException.ThrowIfNull(rows);
        try
        {
            edits.DeleteRows(rows);
            return null;
        }
        catch (TableProException exception)
        {
            return new EditRefusal.Invalid(exception.Error);
        }
    }

    public EditRefusal? RestoreRows(IReadOnlyList<int> rows)
    {
        ArgumentNullException.ThrowIfNull(rows);
        try
        {
            edits.RestoreRows(rows);
            return null;
        }
        catch (TableProException exception)
        {
            return new EditRefusal.Invalid(exception.Error);
        }
    }

    // A data row copies only when its values do exactly; a new row holds what was typed.
    public EditRefusal? CopyRefusal(IReadOnlyList<int> rows)
    {
        ArgumentNullException.ThrowIfNull(rows);
        try
        {
            return rows.Any(row => row >= 0 && row < edits.DataRows && !editor.CopiesExactly(source, row))
                ? EditRefusal.NotCopyable.Instance
                : null;
        }
        catch (TableProException exception)
        {
            return new EditRefusal.Invalid(exception.Error);
        }
    }

    // A data row whose stored value has no editable text is read only, unless the edit needs none; otherwise the core
    // validates the text and drops an edit back to the stored value, and a refusal says why with an edit.* code.
    public EditRefusal? Apply(int row, int column, CellEdit edit)
    {
        if (!edits.IsAdded(row)
            && !TakesWithoutText(edits, row, column, edit)
            && ReadStored(row, column, out _) is { } unreadable)
        {
            return unreadable;
        }

        return edits.SetCell(row, column, edit) is { } failure ? new EditRefusal.Invalid(failure) : null;
    }

    // The stored value as text, null for NULL; a value with no text that writes it back is refused.
    public EditRefusal? ReadStored(int row, int column, out string? stored)
    {
        stored = null;
        try
        {
            if (editor.GetEditStart(source, row, column) is not EditStart.Editable editable)
            {
                return EditRefusal.CellLocked.Instance;
            }

            stored = editable.IsNull ? null : editable.Text;
            return null;
        }
        catch (TableProException exception)
        {
            return new EditRefusal.Invalid(exception.Error);
        }
    }

    // The same plan a save makes, with the values it binds, or why the edits cannot be planned.
    public (IReadOnlyList<PlannedStatement> Statements, CoreError? Failure) Preview()
    {
        try
        {
            var preview = edits.Preview();
            return (preview.Statements, null);
        }
        catch (TableProException exception)
        {
            return ([], exception.Error);
        }
    }

    // Any failure but one the core makes before it sends anything may follow the batch, so it is an unknown outcome.
    public async Task<(RowSaveOutcome? Outcome, CoreError? Failure)> SaveAsync(bool confirmed)
    {
        try
        {
            return (await edits.SaveAsync(confirmed, CancellationToken.None).ConfigureAwait(true), null);
        }
        catch (TableProException exception) when (exception.Error.Codes.Any(NothingSent.Contains))
        {
            return (null, exception.Error);
        }
        catch (TableProException exception)
        {
            return (new RowSaveOutcome.Unknown(exception.Error, null), null);
        }
    }
}
