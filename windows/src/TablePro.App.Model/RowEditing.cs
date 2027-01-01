using TablePro.Interop;

namespace TablePro.App.Model;

// What a tab shows and asks while its rows are edited, the same over a table tab's page and a query tab's result.
public interface IRowEditView
{
    // The edits, or what may be edited, changed.
    void ShowEdits();

    void ShowSaving(bool saving);

    void ShowEditRefusal(EditRefusal refusal);

    void ShowSaveCancelled();

    // The grid has an editor open, whose text counts as a change until it is kept or cancelled.
    bool HasOpenEdit { get; }

    // The grid's open editor keeps its text first; false when the text was refused and the editor stays open.
    bool CommitOpenEdit();

    // A confirmed Discard drops what is still typed and not kept, a refused value included.
    void DiscardOpenEdit();

    void FocusRow(int row);

    Task<bool> ConfirmDiscardAsync();

    // Without Save when offerSave is off, as when the connection is being made read only.
    Task<SaveBeforeClose> AskSaveBeforeCloseAsync(string tab, bool offerSave);

    Task<bool> ConfirmDeleteAsync(string table, int rows);

    Task<bool> ConfirmSaveAsync(string connection, IReadOnlyList<PlannedStatement> statements);

    // A failure takes the place of the statements when the edits cannot be planned.
    Task ShowPreviewAsync(IReadOnlyList<PlannedStatement> statements, CoreError? failure);

    Task ShowSaveFailedAsync(CoreError failure, bool incomplete);

    // Each pasted row becomes a pending row, so a large paste asks first.
    Task<bool> ConfirmPasteAsync(long rows);
}

// The tab whose rows a RowEditing edits. Each member is read again at each step, since a question can outlive the rows.
internal interface IRowEditHost
{
    // Null for a query tab nothing shows the edits of, which then never edits.
    IRowEditView? View { get; }

    // The rows shown with their edits; null while they do not edit.
    EditedRows? Rows { get; }

    // Neither busy nor locked.
    bool CanEdit { get; }

    bool IsLocked { get; }

    // An open editor's text counts.
    bool HasPendingEdits { get; }

    bool CanPreview { get; }

    // The table the delete question names.
    string EditedTable { get; }

    string ConnectionName { get; }

    // Why no edit is taken now: busy, else what locks the rows.
    EditRefusal? Refusal();

    // Just before the first statement goes, with the save already counted as running.
    void SaveStarting();

    void EditsChanged();
}

// A tab's row edits from the first typed cell to the save's answer, each refused, asked about and shown one way.
internal sealed class RowEditing(IRowEditHost host, TabWork work)
{
    // A save that may have landed refuses the next one until the rows are read again or the edits dropped.
    public bool SaveBlocked { get; set; }

    public bool IsSaving { get; private set; }

    // The last save asked for, which a close waits for before it asks about what is left.
    public Task<bool> LastSave { get; private set; } = Task.FromResult(true);

    public bool CanSave => host.CanEdit && host.HasPendingEdits && !SaveBlocked;

    // The grid's own undo and redo, from the core tracker (ADR 0068); a text editor keeps its own.
    public bool CanUndo => host.CanEdit && host.Rows?.Edits is { CanUndo: true } && !SaveBlocked;

    public bool CanRedo => host.CanEdit && host.Rows?.Edits is { CanRedo: true } && !SaveBlocked;

    public void Undo()
    {
        if (CanUndo && host.Rows is { } rows && host.View?.CommitOpenEdit() == true)
        {
            rows.Edits.Undo();
        }
    }

    public void Redo()
    {
        if (CanRedo && host.Rows is { } rows && host.View?.CommitOpenEdit() == true)
        {
            rows.Edits.Redo();
        }
    }

    // The text a cell's editor opens with: the pending edit, else the whole stored value, never the grid's cut text.
    public EditRefusal? StartEdit(int row, int column, out string text)
    {
        text = string.Empty;
        return host.Refusal() ?? host.Rows!.StartEdit(row, column, out text);
    }

    // Read as the save will read it, so a cell the user leaves says why it would not save.
    public EditRefusal? CommitEdit(int row, int column, CellEdit edit)
    {
        ArgumentNullException.ThrowIfNull(edit);
        return host.Refusal() ?? host.Rows!.CommitEdit(row, column, edit);
    }

    public bool CanSetValue(int row, int column, CellValueKind kind) =>
        host.CanEdit && host.Rows is { } rows && EditedRows.CanSetValue(rows.Edits, row, column, kind);

    public EditRefusal? SetValue(int row, int column, CellValueKind kind) =>
        host.Refusal() ?? host.Rows!.SetValue(row, column, kind);

    public bool CanSetBytes(int row, int column) =>
        host.CanEdit && host.Rows is { } rows && EditedRows.CanSetBytes(rows.Edits, row, column);

    public EditRefusal? SetBytes(int row, int column, ReadOnlyMemory<byte> bytes) =>
        host.Refusal() ?? host.Rows!.SetBytes(row, column, bytes);

    // A new row holds the server's value where it has one, else NULL, until the user types.
    public EditRefusal? AddRow(out int row)
    {
        row = -1;
        if (host.Refusal() is { } refused)
        {
            return refused;
        }

        row = host.Rows!.Edits.AddRow();
        return null;
    }

    // Each copy starts its key and the columns the server computes as a new row would, as on macOS.
    public EditRefusal? DuplicateRows(IReadOnlyList<int> rows, out int last)
    {
        ArgumentNullException.ThrowIfNull(rows);
        last = -1;
        return host.Refusal() ?? host.Rows!.DuplicateRows(rows, out last);
    }

    // A new row goes at once; a data row is marked for the save to delete.
    public EditRefusal? DeleteRows(IReadOnlyList<int> rows)
    {
        ArgumentNullException.ThrowIfNull(rows);
        return host.Refusal() ?? host.Rows!.DeleteRows(rows);
    }

    public EditRefusal? RestoreRows(IReadOnlyList<int> rows)
    {
        ArgumentNullException.ThrowIfNull(rows);
        return host.Refusal() ?? host.Rows!.RestoreRows(rows);
    }

    // The same plan a save makes, with the values it binds.
    public async Task PreviewAsync()
    {
        if (host.View is not { } view || !view.CommitOpenEdit() || !host.CanPreview || host.Rows is not { } rows)
        {
            return;
        }

        var (statements, failure) = rows.Preview();
        await view.ShowPreviewAsync(statements, failure).ConfigureAwait(true);
    }

    // True once every change is written, or there was nothing to write; readAgain then shows what the server holds.
    public Task<bool> SaveAsync(Func<Task>? readAgain)
    {
        var save = SaveOnceAsync(readAgain);
        LastSave = save;
        return save;
    }

    private async Task<bool> SaveOnceAsync(Func<Task>? readAgain)
    {
        if (host.View is not { } view || !view.CommitOpenEdit())
        {
            return false;
        }

        if (SaveBlocked || host.IsLocked)
        {
            view.ShowEditRefusal(SaveBlocked ? EditRefusal.SaveBlocked.Instance : host.Refusal()!);
            return false;
        }

        if (!CanSave || host.Rows is not { } rows)
        {
            return false;
        }

        return await RunSaveAsync(view, rows.Edits, readAgain).ConfigureAwait(true);
    }

    // The delete question comes at every Safe Mode level, as on macOS, then the level's own.
    private async Task<bool> RunSaveAsync(IRowEditView view, TableEdits edits, Func<Task>? readAgain)
    {
        SavePreview preview;
        try
        {
            preview = edits.Preview();
        }
        catch (TableProException exception)
        {
            await view.ShowSaveFailedAsync(exception.Error, incomplete: false).ConfigureAwait(true);
            return false;
        }

        if (preview.IsEmpty)
        {
            edits.Discard();
            return true;
        }

        if (preview.Gate == SaveGate.Refuse)
        {
            view.ShowEditRefusal(new EditRefusal.TableLocked(EditLock.ReadOnlyConnection));
            return false;
        }

        var deletes = checked((int)preview.Deletes);
        if (deletes > 0 && !await view.ConfirmDeleteAsync(host.EditedTable, deletes).ConfigureAwait(true))
        {
            return false;
        }

        var confirmed = preview.Gate == SaveGate.Run;
        if (preview.Gate == SaveGate.Confirm)
        {
            if (!await view.ConfirmSaveAsync(host.ConnectionName, preview.Statements).ConfigureAwait(true))
            {
                view.ShowSaveCancelled();
                return false;
            }

            confirmed = true;
        }

        // Asked while the tab closed or its rows went, the save no longer names what it was planned for.
        if (host.Rows is not { } rows || !ReferenceEquals(rows.Edits, edits) || !CanSave)
        {
            return false;
        }

        RowSaveOutcome? outcome = null;
        CoreError? failure = null;
        // A save is not stopped halfway: a close waits for the server's answer and for what the answer changes here.
        await work.RunAsync(async _ =>
        {
            SetSaving(view, true);
            try
            {
                host.SaveStarting();
                (outcome, failure) = await rows.SaveAsync(confirmed).ConfigureAwait(true);
            }
            finally
            {
                SetSaving(view, false);
            }

            // The editor settles the tracker: a commit drops the saved rows, an unknown outcome refuses the next save.
            if (outcome is RowSaveOutcome.Unknown)
            {
                SaveBlocked = true;
                host.EditsChanged();
            }
        }).ConfigureAwait(true);

        // A tab that closed meanwhile says nothing more.
        if (work.IsClosed)
        {
            return outcome is RowSaveOutcome.Saved;
        }

        return await AfterSaveAsync(view, outcome, failure, readAgain).ConfigureAwait(true);
    }

    private static async Task<bool> AfterSaveAsync(
        IRowEditView view, RowSaveOutcome? outcome, CoreError? failure, Func<Task>? readAgain)
    {
        switch (outcome)
        {
            case RowSaveOutcome.Saved:
                if (readAgain is not null)
                {
                    await readAgain().ConfigureAwait(true);
                }

                return true;
            case RowSaveOutcome.RolledBack rolledBack:
                await view.ShowSaveFailedAsync(rolledBack.Error, incomplete: false).ConfigureAwait(true);
                FocusRow(view, rolledBack.Row);
                return false;
            case RowSaveOutcome.Unknown unknown:
                await view.ShowSaveFailedAsync(unknown.Error, incomplete: true).ConfigureAwait(true);
                FocusRow(view, unknown.Row);
                return false;
            default:
                if (failure is not null)
                {
                    await view.ShowSaveFailedAsync(failure, incomplete: false).ConfigureAwait(true);
                }

                return false;
        }
    }

    // The row of the change the engine said the save stopped at.
    private static void FocusRow(IRowEditView view, long? row)
    {
        if (EditedRows.RowOf(row) is { } at)
        {
            view.FocusRow(at);
        }
    }

    private void SetSaving(IRowEditView view, bool saving)
    {
        IsSaving = saving;
        view.ShowSaving(saving);
        host.EditsChanged();
    }
}
