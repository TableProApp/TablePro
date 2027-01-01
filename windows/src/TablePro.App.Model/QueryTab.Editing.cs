using TablePro.DataGrid.Model;
using TablePro.Interop;
using GridCopy = TablePro.Interop.GridCopy;

namespace TablePro.App.Model;

// Why a query result does not edit, found before the core is asked; the core's own reasons come as an EditLock.
public enum ResultEditBlock
{
    SeveralResults,

    // A save writes on another connection, which would not see what the transaction holds.
    OpenTransaction,
    UnknownTransaction,

    // A save writes in the session's database, not the one the tab's connection moved to.
    OtherDatabase,

    // The core could not read the table's columns.
    ColumnsUnread,

    // No statement to read the rows again: Commit or Roll back ran, the run did not finish, or the database changed.
    RunAgain,

    // Run All sent the rows' statement among others, so its rows are not read again on their own.
    Script,
}

// What would replace the result's rows, which the question about their pending edits names.
public enum ResultReplacement
{
    Run,
    Sort,
    Database,
}

// What a query tab shows and asks while its result's rows are edited, as a table tab's view does for its page.
public interface IResultEditView : IRowEditView
{
    // Pending edits would go with the rows shown. Without Save when offerSave is off, as after an unsure save.
    Task<SaveBeforeClose> AskSaveBeforeReplaceAsync(ResultReplacement reason, string table, bool offerSave);
}

// A result that is one keyed table's rows edits as a table tab's page does, and a save reads it again (core ADR 0033).
public sealed partial class QueryTab : IRowsClipboard, IRowEditHost
{
    private readonly RowEditing _rowEditing;
    private EditedRows? _editing;

    // What locked the result's rows when they were read, as a key the core cannot read back exactly.
    private EditLock? _resultLock;
    private ResultEditBlock? _resultBlock;

    // The statement whose rows the editor was opened on, and the sort it ran with, which a save runs again.
    private string? _ranSql;
    private GridSort _ranSort = GridSort.None;

    // Where an editor opened without a database landed: the session's own, when the connection names none.
    private string? _home;

    // The result's pending changes, made anew for each result that edits.
    public TableEdits? ResultEdits => _editing?.Edits;

    // The connection's lock now, else what locked the rows when they were read.
    public EditLock? ResultLock => _editing is { } editing ? editing.Editor.Lock ?? _resultLock : null;

    // The core opened an editor on the result and found nothing to lock it, so Save reaches its rows.
    public bool EditsResult => _editing is not null && _resultLock is null;

    // The grid opens an editor, which a block or a lock then refuses with its reason.
    public bool ResultAcceptsEdits =>
        (_editing is not null || _resultBlock is not null)
        && !IsRunning && !IsSavingRows && !_sorting && !_switching && !_work.IsClosed;

    public bool CanEditResult => _editing is not null && ResultRefusal() is null;

    public bool IsSavingRows => _rowEditing.IsSaving;

    // An open editor counts, so Save takes it and every close asks; both keep its text first.
    public bool HasPendingRows =>
        _editing is { } editing && (editing.Edits.HasChanges || _resultView?.HasOpenEdit == true);

    public bool CanSaveRows => _rowEditing.CanSave;

    public bool CanDiscardRows => HasPendingRows && !IsRunning && !IsSavingRows;

    public bool CanPreviewRows => HasPendingRows && !IsSavingRows;

    public bool CanUndoRows => _rowEditing.CanUndo;

    public bool CanRedoRows => _rowEditing.CanRedo;

    public void UndoRows() => _rowEditing.Undo();

    public void RedoRows() => _rowEditing.Redo();

    public int FirstColumnToFill => _editing is { } editing ? EditedRows.FirstColumnToFill(editing.Edits.Columns) : 0;

    public bool IsDeleted(int row) => _editing?.Edits.IsDeleted(row) == true;

    public EditRefusal? StartEdit(int row, int column, out string text) =>
        _rowEditing.StartEdit(row, column, out text);

    public EditRefusal? CommitEdit(int row, int column, string text) =>
        CommitEdit(row, column, new CellEdit.Text(text));

    // What a type's editor picked.
    public EditRefusal? CommitEdit(int row, int column, CellEdit edit) => _rowEditing.CommitEdit(row, column, edit);

    public bool CanSetValue(int row, int column, CellValueKind kind) => _rowEditing.CanSetValue(row, column, kind);

    public EditRefusal? SetValue(int row, int column, CellValueKind kind) => _rowEditing.SetValue(row, column, kind);

    public bool CanSetBytes(int row, int column) => _rowEditing.CanSetBytes(row, column);

    public EditRefusal? SetBytes(int row, int column, ReadOnlyMemory<byte> bytes) =>
        _rowEditing.SetBytes(row, column, bytes);

    public EditRefusal? AddRow(out int row) => _rowEditing.AddRow(out row);

    public EditRefusal? DuplicateRows(IReadOnlyList<int> rows, out int last) => _rowEditing.DuplicateRows(rows, out last);

    public EditRefusal? DeleteRows(IReadOnlyList<int> rows) => _rowEditing.DeleteRows(rows);

    public EditRefusal? RestoreRows(IReadOnlyList<int> rows) => _rowEditing.RestoreRows(rows);

    public bool CanCopyAs(CopyAs format) =>
        RowsClipboard.CanCopy(format, _editing?.Edits, _results.ShownSet, _session);

    // rows are grid rows and columns the set's in the order the grid shows them; the work runs off the UI thread.
    public PendingCopy? CopyAs(CopyAs format, IReadOnlyList<int> rows, IReadOnlyList<int> columns, int inClauseColumn) =>
        RowsClipboard.Copy(
            format,
            _editing?.Edits,
            _results.ShownSet,
            _session,
            rows,
            columns,
            inClauseColumn,
            () => (_editing?.Edits, _results.ShownSet));

    public Func<string?>? CopyCells(IReadOnlyList<int> rows, IReadOnlyList<int> columns, bool withHeaders) =>
        RowsClipboard.Cells(_editing?.Edits, _results.ShownSet, rows, columns, withHeaders);

    public bool CanPaste => CanEditResult;

    public async Task<PasteOutcome> PasteAsync(
        Func<Task<(PasteSource? Source, PasteOutcome? Ended)>> clipboard, PasteTarget target)
    {
        if (ResultRefusal() is { } refused)
        {
            return new PasteOutcome.Rejected(refused);
        }

        if (_editing is not { } editing || _resultView is not { } view)
        {
            return PasteOutcome.Changed.Instance;
        }

        return await RowsClipboard.PasteAsync(
                editing,
                clipboard,
                target,
                view.ConfirmPasteAsync,
                () => ReferenceEquals(_editing, editing),
                ResultRefusal)
            .ConfigureAwait(true);
    }

    // After a save whose outcome is unknown, the statement runs again so the rows show what the server holds.
    public async Task DiscardRowsAsync()
    {
        if (_resultView is not { } view)
        {
            return;
        }

        // The open edit goes with the rest; kept or not, it is not saved.
        view.CommitOpenEdit();
        if (!CanDiscardRows || !await view.ConfirmDiscardAsync().ConfigureAwait(true) || _editing is not { } editing)
        {
            return;
        }

        var reread = _rowEditing.SaveBlocked;
        _rowEditing.SaveBlocked = false;
        editing.Edits.Discard();
        if (reread)
        {
            await RereadAsync().ConfigureAwait(true);
        }
    }

    public bool HasDatabaseChanges => HasPendingRows;

    // The statement runs again, since its rows are the old database's; a slow one doesn't hold the restore up.
    public async Task DropDatabaseChangesAsync()
    {
        await _rowEditing.LastSave.ConfigureAwait(true);
        if (!HasPendingRows || _editing is not { } editing)
        {
            return;
        }

        _resultView?.DiscardOpenEdit();
        _rowEditing.SaveBlocked = false;
        editing.Edits.Discard();
        _ = RereadAsync();
    }

    public Task PreviewRowsAsync() => _rowEditing.PreviewAsync();

    // True once every change is written, or there was nothing to write; the statement then runs again.
    public Task<bool> SaveRowsAsync() => _editing is null ? Task.FromResult(false) : _rowEditing.SaveAsync(RereadAsync);

    private EditRefusal? ResultRefusal()
    {
        if (!ResultAcceptsEdits)
        {
            return EditRefusal.Busy.Instance;
        }

        if (_resultBlock is { } block)
        {
            return new EditRefusal.ResultBlocked(block);
        }

        return ResultLock is { } locked ? new EditRefusal.TableLocked(locked) : null;
    }

    // The edits name rows of the set shown, so a run, a sort or a database switch asks first while any is pending: Save
    // goes on only once every change is written, Don't save drops them, and Cancel keeps them and the rows.
    private async Task<bool> MayReplaceResultAsync(ResultReplacement reason, bool rowsStay = false)
    {
        if (_editing is null || _resultView is not { } view)
        {
            return true;
        }

        // An open edit is a change too; one the grid cannot keep holds the run back while it shows why.
        if (!view.CommitOpenEdit())
        {
            return false;
        }

        if (!HasPendingRows)
        {
            return true;
        }

        _confirming = true;
        try
        {
            while (HasPendingRows)
            {
                switch (await view.AskSaveBeforeReplaceAsync(reason, EditedTable, CanSaveRows).ConfigureAwait(true))
                {
                    // Rows that stay shown are read again as after any save; a run brings its own.
                    case SaveBeforeClose.Save:
                        if (!await _rowEditing.SaveAsync(rowsStay ? RereadAsync : null).ConfigureAwait(true))
                        {
                            return false;
                        }

                        break;
                    case SaveBeforeClose.DontSave:
                        // A save that may have landed stays blocked until rows are read again, which a held sort does
                        // not do.
                        _editing?.Edits.Discard();
                        return true;
                    default:
                        return false;
                }
            }

            return true;
        }
        finally
        {
            _confirming = false;
        }
    }

    // What only the app knows refuses first; then the core says whether the rows are one keyed table's.
    private async Task BindResultAsync(string sql, CancellationToken cancellationToken)
    {
        if (_resultView is null || _work.IsClosed || _results.ResultSetCount == 0)
        {
            return;
        }

        await LearnHomeAsync(cancellationToken).ConfigureAwait(true);
        if (_work.IsClosed)
        {
            return;
        }

        if (BlockFor() is { } block)
        {
            ReleaseResult(block);
            return;
        }

        var rows = _results.ShownSet;
        ITableEditor editor;
        try
        {
            editor = await _session.OpenResultEditorAsync(sql, rows, cancellationToken).ConfigureAwait(true);
        }
        catch (TableProException)
        {
            if (!_work.IsClosed)
            {
                ReleaseResult(ResultEditBlock.ColumnsUnread);
            }

            return;
        }

        if (_work.IsClosed)
        {
            editor.Dispose();
            return;
        }

        _ranSql = sql;
        _ranSort = _sort;
        Bind(editor, rows);
    }

    // What only the app knows (core ADR 0033): several results, a transaction, another database, no statement.
    private ResultEditBlock? BlockFor()
    {
        if (_results.ResultSetCount > 1)
        {
            return ResultEditBlock.SeveralResults;
        }

        if (_results.Transaction == TransactionState.Unknown)
        {
            return ResultEditBlock.UnknownTransaction;
        }

        if (_results.Transaction != TransactionState.Idle)
        {
            return ResultEditBlock.OpenTransaction;
        }

        if (InOtherDatabase())
        {
            return ResultEditBlock.OtherDatabase;
        }

        return _statement is null || _results.Outcome is not QueryOutcome.Completed ? ResultEditBlock.RunAgain : null;
    }

    // A connection that names no database saves in the one its login lands in, which the server lists as its default.
    private async Task LearnHomeAsync(CancellationToken cancellationToken)
    {
        if (_session.Database is not null || _home is not null || _listedDefault is not null
            || (_editor?.Database ?? Database) is null)
        {
            return;
        }

        try
        {
            var listed = await _session.GetDatabasesAsync(cancellationToken).ConfigureAwait(true);
            _listedDefault = listed.FirstOrDefault(entry => entry.IsDefault)?.Name;
        }
        catch (TableProException)
        {
            // Unknown, it stays refused as another database.
        }
    }

    // The editor's database as the server last said, else the one the tab opened it in, against the session's own.
    private bool InOtherDatabase()
    {
        var home = _session.Database ?? _home ?? _listedDefault;
        var ran = _editor?.Database ?? Database;
        return ran is not null && !string.Equals(ran, home, StringComparison.Ordinal);
    }

    // New edits for the set shown, with what locks its rows.
    private void Bind(ITableEditor editor, ResultSet? rows)
    {
        ReleaseResult();
        EditLock? locked;
        try
        {
            locked = editor.LockFor(rows);
        }
        catch (TableProException)
        {
            // Rows whose locks cannot be read are only read.
            editor.Dispose();
            ReleaseResult(ResultEditBlock.RunAgain);
            return;
        }

        var count = (int)Math.Clamp(_results.ShownRowCount, 0, int.MaxValue);
        _editing = new EditedRows(editor, new TableEdits(editor, rows, count), rows);
        _resultLock = locked;
        _editing.Edits.Changed += OnResultEditsChanged;
        ResultEditsChanged();
    }

    // The editor and its edits go with the rows they were opened on; a block says why the rows shown do not edit.
    private void ReleaseResult(ResultEditBlock? block = null)
    {
        var shown = _editing is not null || _resultBlock is not null || block is not null;
        if (_editing is { } editing)
        {
            editing.Edits.Changed -= OnResultEditsChanged;
            editing.Editor.Dispose();
        }

        _editing = null;
        _resultLock = null;
        _resultBlock = block;
        _rowEditing.SaveBlocked = false;
        if (shown)
        {
            ResultEditsChanged();
        }
    }

    // A held sort shows a sorted copy of the same rows, which the editor reads as well; any other set ends the edits.
    private void OnShownSetChanged(object? sender, EventArgs e)
    {
        if (_editing is not { } editing || ReferenceEquals(_results.ShownSet, editing.Source))
        {
            return;
        }

        if (_sorting && _results.ShownSet is { } sorted && !editing.Edits.HasChanges)
        {
            editing.Edits.Changed -= OnResultEditsChanged;
            _editing = null;
            var blocked = _rowEditing.SaveBlocked;
            Bind(editing.Editor, sorted);
            _rowEditing.SaveBlocked = blocked;
            return;
        }

        ReleaseResult();
    }

    private void OnResultEditsChanged(object? sender, EventArgs e) => ResultEditsChanged();

    private void ResultEditsChanged()
    {
        _resultView?.ShowEdits();
        StateChanged?.Invoke(this, EventArgs.Empty);
    }

    // Rows came and went, so the statement runs again, as the Linux app reads them; the history keeps only typed runs.
    private async Task RereadAsync()
    {
        if (_ranSql is not { } sql || IsRunning || _work.IsClosed)
        {
            return;
        }

        // A sort the rows took here rather than in the statement is applied again to the rows read.
        var held = _sort != _ranSort ? _sort : GridSort.None;
        _sort = _ranSort;
        if (await RunSqlAsync(sql, record: false).ConfigureAwait(true) && held != GridSort.None && !_work.IsClosed)
        {
            await _work.RunAsync(token => SortHeldRowsAsync(held, token)).ConfigureAwait(true);
        }
    }

    IRowEditView? IRowEditHost.View => _resultView;

    EditedRows? IRowEditHost.Rows => _editing;

    bool IRowEditHost.CanEdit => CanEditResult;

    bool IRowEditHost.IsLocked => ResultLock is not null;

    bool IRowEditHost.HasPendingEdits => HasPendingRows;

    bool IRowEditHost.CanPreview => CanPreviewRows;

    string IRowEditHost.EditedTable => EditedTable;

    private string EditedTable => _editing?.Editor.Table?.Name ?? Title;

    string IRowEditHost.ConnectionName => _session.Name;

    EditRefusal? IRowEditHost.Refusal() => ResultRefusal();

    // The session keeps no result, so there is no file to write before the save.
    void IRowEditHost.SaveStarting()
    {
    }

    void IRowEditHost.EditsChanged() => ResultEditsChanged();
}
