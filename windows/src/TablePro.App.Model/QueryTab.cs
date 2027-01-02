using System.Diagnostics;
using TablePro.DataGrid.Model;
using TablePro.Interop;

namespace TablePro.App.Model;

// What a query tab shows and asks, which its view words.
public interface IQueryTabView
{
    string SelectedText { get; }

    // Where SelectedText starts in DocumentText; null when it joins several selections.
    int? SelectedTextStart { get; }

    string WholeText { get; }

    // The editor's own text, which the caret and a statement's place count in.
    string DocumentText { get; }

    int Caret { get; }

    // The first line of each folded region, which a session keeps.
    IReadOnlyList<int> FoldedLines { get; }

    // The history keeps a run's failure in the words the results pane showed for it.
    string TimedOutMessage { get; }

    string WordError(CoreError failure);

    void SelectStatement(int start, int length);

    void ShowNoStatement();

    // Offered after a failed run whose server said where; the offset counts in DocumentText.
    void ShowErrorPosition(int offset);

    void ShowRefused();

    // The script stopped halfway and the tab rolled it back.
    void ShowScriptUndone();

    // The script stopped, and the tab's connection is not as it was before.
    void ShowScriptNotUndone();

    // The script was not sent: its own rollback would take the person's open transaction along.
    void ShowScriptNeedsNoTransaction();

    // The run was not sent, since what the tab had set up went with its connection.
    void ShowSessionLost(SessionLoss loss);

    // The run was not sent, since the tab opens a new connection in database, and what it had set up goes with the old.
    void ShowSessionLeft(string database, IReadOnlyList<SessionStateKind> kinds);

    // The run's own error, and what went with the connection it lost.
    void ShowRunLost(CoreError failure, SessionLoss loss);

    void ShowSortedHeld(long rows);

    // A changed state opens the bar again, since Narrator reads an InfoBar when it opens.
    void ShowTransaction(TransactionState state, bool changed, bool canCommit);

    void ShowRunning(bool running);

    Task<bool> ConfirmWritesAsync(RunGate gate, string connection);

    Task<bool> ConfirmRollBackAsync();

    void CloseEditor();
}

public enum DiskChange
{
    None,
    Changed,
    Gone,
}

public enum SaveOverChange
{
    Overwrite,
    Reload,
    Cancel,
}

// What a query tab with a .sql file behind it shows and asks, which its view words.
public interface IQueryFileView
{
    // The editor's text becomes the file's, as Reload asks.
    void ReplaceText(string text);

    // Null when the picker was dismissed.
    Task<string?> PickSavePathAsync(string suggestedName, string? folder);

    // Without Save when offerSave is off.
    Task<SaveBeforeClose> AskSaveBeforeCloseAsync(string tab, bool offerSave);

    Task<SaveOverChange> AskSaveOverChangeAsync(string path);

    // None takes the bar away.
    void ShowDiskChange(DiskChange change);

    // A SqlFileEncodingException names the character the file's encoding cannot store.
    Task ShowSaveFailedAsync(string path, Exception failure);

    Task ShowReloadFailedAsync(string path, Exception failure);
}

// Start is its place in the text, null when it joins several selections.
public sealed record TypedStatement(string Text, int? Start);

// A typed run the server refused: its SQL and the words the results pane showed, which Fix with AI sends.
public sealed record RunFailure(string Statement, string Error);

// The switcher's lists, user databases before the engine's own.
public sealed record DatabaseChoices(
    IReadOnlyList<string> UserDatabases,
    IReadOnlyList<string> SystemDatabases,
    string? Current);

// Told is set once a run stopped to say what goes with the connection.
internal sealed record LeavingEditor(ITabEditor Editor, string? Database, bool Told);

// One editor connection for the tab, so a transaction holds from one run to the next.
public sealed partial class QueryTab : IWorkspaceTab
{
    // How the core writes it around a SQLite table change (core/crates/core/src/ddl/rebuild_script.rs).
    private const string ForeignKeysOff = "PRAGMA foreign_keys = OFF";

    // How a compare's script for SQL Server begins (core/crates/drivers/mssql/src/ddl.rs).
    private const string UndoesItself = "SET XACT_ABORT ON";

    // What File, Open file takes as SQL, as the picker lists them.
    private static readonly string[] SqlExtensions = [".sql", ".psql", ".pgsql"];

    private readonly ITabSession _session;
    private readonly IQueryTabView _view;
    private readonly IResultsView _results;
    private readonly DataModel _dataModel;
    private readonly Func<AppSettings> _settings;
    private readonly bool _stopsAtError;
    private readonly IHistoryRecorder? _history;
    private readonly IQueryFileView? _files;
    private readonly IResultEditView? _resultView;
    private readonly TabWork _work = new();
    private ITabEditor? _editor;

    // The connection a move to another database leaves with what the tab had set up on it, open until a run opens one
    // there, so going back still has it.
    private LeavingEditor? _leaving;

    // What went with a lost connection and no run has said, which stops the next one.
    private SessionLoss? _untold;
    private Task? _closing;

    // Set while a run waits for its connection, which Stop ends too.
    private CancellationTokenSource? _readying;
    private ITabRun? _run;
    private ITabScriptRun? _scriptRun;
    private string? _statement;
    private GridSort _sort = GridSort.None;
    private bool _sorting;
    private bool _confirming;
    private bool _switching;

    // The open transaction changed the catalog, which shows once it commits.
    private bool _catalogWaits;
    private string? _listedDefault;
    private SqlFileFormat _format = SqlFileFormat.Utf8;
    private SqlFileStamp? _stamp;
    private string? _savedText;
    private Task<bool>? _saving;

    // A restored file tab whose file is still being read, which no check or save compares with yet.
    private bool _awaitingFile;
    private bool _checking;
    private (DiskChange Change, SqlFileStamp? Stamp)? _shownChange;
    private (DiskChange Change, SqlFileStamp? Stamp)? _dismissedChange;

    // onDisk is the file as the view read it, null when it could not be; the view's text may differ from it.
    public QueryTab(
        string title,
        ITabSession session,
        IQueryTabView view,
        IResultsView results,
        DataModel dataModel,
        Func<AppSettings> settings,
        IHistoryRecorder? history = null,
        string? database = null,
        IQueryFileView? files = null,
        string? filePath = null,
        SqlFileRead? onDisk = null,
        bool baselineUnknown = false,
        bool restoring = false,
        IResultEditView? resultEdits = null,
        string? customTitle = null,
        bool? wrapText = null,
        TeamQueryOrigin? teamQuery = null,
        TeamLibraryModel? teams = null,
        ITeamQueryView? teamView = null,
        LiveQueryEditing? live = null,
        bool stopsAtError = false)
    {
        ArgumentNullException.ThrowIfNull(title);
        ArgumentNullException.ThrowIfNull(session);
        ArgumentNullException.ThrowIfNull(view);
        ArgumentNullException.ThrowIfNull(results);
        ArgumentNullException.ThrowIfNull(settings);
        AutomaticTitle = title;
        _session = session;
        _view = view;
        _results = results;
        _dataModel = dataModel;
        _settings = settings;
        _history = history;
        _files = files;
        _resultView = resultEdits;
        _teams = teams;
        _teamView = teamView;
        _stopsAtError = stopsAtError;
        _rowEditing = new RowEditing(this, _work);
        // Read once: a later change of the setting is for new tabs, not this one.
        WrapsText = wrapText ?? settings().GridWrapText;
        Database = Kept(database);
        if (files is not null && !string.IsNullOrEmpty(filePath))
        {
            FilePath = filePath;
            AutomaticTitle = Path.GetFileName(filePath);
            if (onDisk is not null)
            {
                _format = onDisk.Format;
                _stamp = onDisk.Stamp;
                _savedText = baselineUnknown ? null : onDisk.Text;
            }

            IsDirty = TextDiffers();
            _awaitingFile = restoring && onDisk is null;
        }
        else if (teamQuery is not null && files is not null && teams is not null && teamView is not null)
        {
            TeamQuery = teamQuery;
            Live = live;
            if (live is not null)
            {
                live.Changed += (_, _) => FollowLiveVault();
            }

            AutomaticTitle = teamQuery.Name;
            IsDirty = TeamUnsaved;
        }
        else
        {
            CustomTitle = QueryTitles.Normalize(customTitle);
        }

        _results.ShownSetChanged += OnShownSetChanged;
    }

    public event EventHandler? StateChanged;

    // The file the tab wrote, for File > Open Recent.
    public event EventHandler<string>? FileSaved;

    // A run the user started ended, cancelled or not; a sort or a commit is not one.
    public event EventHandler<RunEnd>? RunEnded;

    // What a run or a commit did to the catalog can be read now, so the sidebar lists it again.
    public event EventHandler? CatalogChanged;

    // Whether the tab's grid wraps long values, which the View menu and the header menu turn on and off.
    public bool WrapsText { get; private set; }

    public void SetWrapsText(bool wraps)
    {
        if (WrapsText == wraps)
        {
            return;
        }
        WrapsText = wraps;
        // The workspace drops its cached snapshot on this, so the session keeps the choice.
        StateChanged?.Invoke(this, EventArgs.Empty);
    }

    // What the strip, the share sheet and Save As show: the typed name, else the automatic title.
    public string Title => CustomTitle ?? AutomaticTitle;

    // Query N, the title a caller gave, or the file's name: what an emptied typed name goes back to.
    public string AutomaticTitle { get; private set; }

    // Null until one is typed; a file's name takes over from it once the tab has a file.
    public string? CustomTitle { get; private set; }

    // A tab on a file or a team's query is named for it, so only a query with neither takes a typed name.
    public bool CanRename => FilePath is null && TeamQuery is null && !_work.IsClosed;

    public TabKind Kind => TabKind.Query;

    // Where each editor connection the tab opens runs; null for the connection's own.
    public string? Database { get; private set; }

    // The tab's own, else the connection's, else the one the server listed as the login's.
    public string? ShownDatabase => Database ?? _session.Database ?? _listedDefault;

    public bool ShowsDatabases => _session.Layout != DatabaseLayout.OneDatabase;

    // As the Linux app waits: a move would part a run or a transaction from the database it began in.
    public bool CanPickDatabase =>
        !IsRunning && !IsSavingRows && !_confirming && !_switching && !_work.IsClosed
        && !WorkspaceNotices.Holds(Transaction);

    public bool IsRunning { get; private set; }

    public TransactionState Transaction { get; private set; }

    public string? FilePath { get; private set; }

    // The text differs from the file, or the team's query, as last read or saved; set as the view reports edits.
    public bool IsDirty { get; private set; }

    public bool HasUnsavedChanges => DocumentUnsaved || HasPendingRows;

    // The typed SQL whose results the tab shows, which a result share sends; null after Commit or Roll back.
    public string? LastStatement => _statement;

    // The last typed run, when the server refused it; null once another run starts.
    public RunFailure? LastFailure { get; private set; }

    // What Explain, Review and Optimize with AI send: the selection, else the statement the caret is in, as Run
    // statement takes it. Null when there is none.
    public string? AssistantStatement() => StatementHere()?.Text;

    // With its place, which Explain's question about other people's changes needs.
    public TypedStatement? StatementHere()
    {
        Live?.Session?.Sync();
        var selected = _view.SelectedText;
        if (!string.IsNullOrWhiteSpace(selected))
        {
            return Trimmed(selected, _view.SelectedTextStart);
        }

        var text = _view.DocumentText;
        if (_session.StatementAt(text, _view.Caret) is not { } statement)
        {
            return null;
        }

        // The range stops before its terminator, which the assistant sees as the user wrote it.
        var (start, length) = statement.GetOffsetAndLength(text.Length);
        var end = start + length;
        var after = end;
        while (after < text.Length && text[after] is ' ' or '\t')
        {
            after++;
        }

        if (after < text.Length && text[after] == ';')
        {
            end = after + 1;
        }

        return Trimmed(text[start..end], start);
    }

    private static TypedStatement? Trimmed(string text, int? start)
    {
        var found = text.Trim();
        return found.Length > 0 ? new TypedStatement(found, start + text.Length - text.TrimStart().Length) : null;
    }

    // Read afresh, since the view reports edits a moment later than they land; a file still being written counts too.
    private bool FileUnsaved => (FilePath is not null && TextDiffers()) || _saving is { IsCompleted: false };

    // A scratch tab's text is kept in the session, so only a file's or a team query's is asked about, with the result's
    // rows.
    public async Task<bool> ConfirmCloseAsync(bool offerSave)
    {
        // A row save in flight is waited for, never asked about halfway; what it left pending is asked about after.
        await _rowEditing.LastSave.ConfigureAwait(true);
        // An open edit the grid cannot keep holds the close back while it shows why.
        if (_editing is not null && _resultView is { } view && !view.CommitOpenEdit())
        {
            return false;
        }

        var rows = HasPendingRows;
        var document = _files is not null && DocumentUnsaved;
        if (!rows && !document)
        {
            return true;
        }

        // A read-only connection takes away Save for the rows; a file is written here, not to the database.
        var saves = offerSave || !rows;
        var answer = rows
            ? await _resultView!.AskSaveBeforeCloseAsync(Title, saves).ConfigureAwait(true)
            : await _files!.AskSaveBeforeCloseAsync(Title, offerSave: true).ConfigureAwait(true);
        switch (answer)
        {
            // The rows are read again after their save: the file's save, or another tab's answer, can keep this one open.
            case SaveBeforeClose.Save when saves:
                if (rows && !await SaveRowsAsync().ConfigureAwait(true))
                {
                    return false;
                }

                // Text typed while the file was written is still unsaved, so the tab stays.
                return !document || (await SaveAsync().ConfigureAwait(true) && !DocumentUnsaved);
            case SaveBeforeClose.DontSave:
                return true;
            default:
                return false;
        }
    }

    // An empty name goes back to the automatic title; false when the shown title stays as it was.
    public bool Rename(string? name)
    {
        var custom = QueryTitles.Normalize(name);
        if (!CanRename || custom == CustomTitle)
        {
            return false;
        }

        CustomTitle = custom;
        // The workspace drops its cached snapshot on this, so the session keeps the new name.
        StateChanged?.Invoke(this, EventArgs.Empty);
        return true;
    }

    // Don't Save leaves the file as it was; the text stays with the tab either way, as macOS keeps a closed tab's SQL.
    public SessionTab Snapshot() => new()
    {
        Kind = TabKind.Query,
        // Apart from the typed name, so one emptied after a relaunch or a reopen goes back to it.
        Title = AutomaticTitle,
        CustomTitle = CustomTitle,
        Sql = _view.WholeText,
        Database = Database,
        FilePath = FilePath,
        FileStamp = FilePath is null ? null : _stamp,
        FileUnsaved = FilePath is null ? TeamUnsaved : TextDiffers(),
        TeamQuery = TeamQuery,
        FoldedLines = _view.FoldedLines is { Count: > 0 } folded ? [.. folded] : null,
        WrapText = WrapsText,
        StopsAtError = _stopsAtError,
    };

    // The server rolls the transaction back once the app ends, so a relaunch can say so.
    public SessionTab WithPendingWork(SessionTab snapshot)
    {
        ArgumentNullException.ThrowIfNull(snapshot);
        return snapshot with
        {
            HeldTransaction = snapshot.HeldTransaction || WorkspaceNotices.Holds(Transaction),
            RecoverFile = snapshot.FileUnsaved,
        };
    }

    public async Task RunAsync()
    {
        if (IsRunning || IsSavingRows || _confirming || _switching || _work.IsClosed)
        {
            return;
        }

        Live?.Session?.Sync();
        var selected = _view.SelectedText;
        if (RollsBackTheOpenTransaction(string.IsNullOrWhiteSpace(selected) ? _view.DocumentText : selected))
        {
            _view.ShowScriptNeedsNoTransaction();
            return;
        }

        if (!string.IsNullOrWhiteSpace(selected))
        {
            await RunTypedAsync(selected, _view.SelectedTextStart).ConfigureAwait(true);
            return;
        }

        // One statement runs as Run statement does, so its rows can still be sorted by running it again and edited.
        var text = _view.DocumentText;
        var plan = _session.PlanScript(text);
        if (plan.Batches is [] or [{ Batch.Repeat: <= 1 }])
        {
            await RunTypedAsync(_view.WholeText, 0).ConfigureAwait(true);
            return;
        }

        await RunScriptAsync(text, plan).ConfigureAwait(true);
    }

    // The statement is selected first so the tab shows which of its statements ran, as the Linux app does.
    public async Task RunStatementAsync()
    {
        if (IsRunning || IsSavingRows || _confirming || _switching || _work.IsClosed)
        {
            return;
        }

        Live?.Session?.Sync();
        var text = _view.DocumentText;
        if (_session.StatementAt(text, _view.Caret) is not { } statement)
        {
            _view.ShowNoStatement();
            return;
        }

        var (start, length) = statement.GetOffsetAndLength(text.Length);
        _view.SelectStatement(start, length);
        await RunTypedAsync(text[statement], start).ConfigureAwait(true);
    }

    // The server counts code points from 1 in the text sent, and the document keeps each line break as one '\n'.
    public static int? ErrorOffset(int start, string sent, int position)
    {
        ArgumentNullException.ThrowIfNull(sent);
        if (position < 1)
        {
            return null;
        }

        var offset = start;
        var index = 0;
        for (var walked = 1; walked < position && index < sent.Length; walked++)
        {
            var width = char.IsSurrogatePair(sent, index) ? 2 : 1;
            var pairedReturn = sent[index] == '\r' && index + 1 < sent.Length && sent[index + 1] == '\n';
            offset += pairedReturn ? 0 : width;
            index += width;
        }

        return offset;
    }

    public void Stop()
    {
        _readying?.Cancel();
        _run?.Cancel();
        _scriptRun?.Cancel();
    }

    public Task CommitAsync() => EndTransactionAsync(commit: true);

    public async Task RollBackAsync()
    {
        if (await _view.ConfirmRollBackAsync().ConfigureAwait(true))
        {
            await EndTransactionAsync(commit: false).ConfigureAwait(true);
        }
    }

    // Only one query that reads runs again: running a script or a write again would repeat it.
    public async Task SortAsync(GridSort sort)
    {
        if (IsRunning || IsSavingRows || _sorting || _switching
            || !await MayReplaceResultAsync(ResultReplacement.Sort, rowsStay: SortedBy(sort) is null).ConfigureAwait(true)
            || IsRunning || _sorting || _switching)
        {
            _results.Sort = _sort;
            return;
        }

        // Asked again, since the question can outlive the result.
        if (SortedBy(sort) is not { } sorted)
        {
            // The close cancels it and waits for it, since it clears the sets the sort reads.
            await _work.RunAsync(token => SortHeldRowsAsync(sort, token)).ConfigureAwait(true);
            return;
        }

        _sort = sort;
        await RunSqlAsync(sorted, record: false).ConfigureAwait(true);
    }

    // Null where the rows held are sorted instead.
    private string? SortedBy(GridSort sort)
    {
        var columns = _results.Columns.Select(column => column.Name).ToList();
        return _statement is null || _results.ResultSetCount != 1 || sort.Column >= columns.Count
            ? null
            : SortedQuery(_statement, columns, sort.Column, sort.Direction == SortDirection.Ascending);
    }

    // The grid shows another set of the run, unsorted.
    public void ResultPicked() => _sort = GridSort.None;

    // Read each time the switcher opens; null when the server refused, which the results pane says.
    public async Task<DatabaseChoices?> GetDatabaseChoicesAsync()
    {
        IReadOnlyList<SchemaEntry>? listed = null;
        await _work.RunAsync(async token =>
        {
            try
            {
                listed = await _session.GetDatabasesAsync(token).ConfigureAwait(true);
            }
            catch (TableProException exception)
            {
                if (!_work.IsClosed)
                {
                    _results.ShowError(exception.Error);
                }
            }
        }).ConfigureAwait(true);
        if (listed is null || _work.IsClosed)
        {
            return null;
        }

        var listedDefault = listed.FirstOrDefault(entry => entry.IsDefault)?.Name;
        if (listedDefault != _listedDefault)
        {
            _listedDefault = listedDefault;
            StateChanged?.Invoke(this, EventArgs.Empty);
        }

        return new DatabaseChoices(
            [.. listed.Where(entry => !entry.IsSystem).Select(entry => entry.Name)],
            [.. listed.Where(entry => entry.IsSystem).Select(entry => entry.Name)],
            ShownDatabase);
    }

    // An open editor moves with its temporary tables and settings where the engine can move a connection.
    public async Task PickDatabaseAsync(string database)
    {
        ArgumentException.ThrowIfNullOrEmpty(database);
        if (!CanPickDatabase || database == ShownDatabase
            || !await MayReplaceResultAsync(ResultReplacement.Database, rowsStay: true).ConfigureAwait(true)
            || !CanPickDatabase)
        {
            return;
        }

        _switching = true;
        StateChanged?.Invoke(this, EventArgs.Empty);
        try
        {
            await _work.RunAsync(token => MoveEditorAsync(database, token)).ConfigureAwait(true);
        }
        finally
        {
            _switching = false;
            StateChanged?.Invoke(this, EventArgs.Empty);
        }

        await LookForLossAsync().ConfigureAwait(true);
    }

    // The view reports an edit; a file tab works out whether its text still matches the file.
    public void TextEdited() => UpdateDirty();

    // To its file; Save As when it has none or the file is gone.
    public Task<bool> SaveAsync() => Saving(saveAs: false);

    public Task<bool> SaveAsAsync() => Saving(saveAs: true);

    // A bar the user closed stays closed until the file changes again.
    // Every file operation is tab work, so a close waits for it and nothing it finds reaches a closed tab.
    public Task CheckDiskAsync() => _work.RunAsync(_ => CheckDiskOnceAsync());

    private async Task CheckDiskOnceAsync()
    {
        if (_files is null || FilePath is not { } path || _checking || _awaitingFile || _work.IsClosed)
        {
            return;
        }

        _checking = true;
        try
        {
            var seen = SqlFile.Stamp(path);
            var change = DiskChange.None;
            if (seen is null)
            {
                change = DiskChange.Gone;
            }
            else if (seen != _stamp && await ChangedOnDiskAsync(path).ConfigureAwait(true))
            {
                change = DiskChange.Changed;
            }

            if (path != FilePath || _work.IsClosed)
            {
                return;
            }

            var shown = (change, seen);
            if (change != DiskChange.None && shown == _dismissedChange)
            {
                return;
            }

            _shownChange = shown;
            _files.ShowDiskChange(change);
        }
        finally
        {
            _checking = false;
        }
    }

    public void DiskChangeDismissed() => _dismissedChange = _shownChange;

    // A restored file tab reads its file once it is in the strip, off the UI thread: a clean one takes the file's text
    // unless it was edited meanwhile, and the file becomes what a check and a save compare with.
    public Task LoadRestoredFileAsync(SqlFileStamp? savedStamp, bool unsaved) =>
        _work.RunAsync(_ => LoadRestoredFileOnceAsync(savedStamp, unsaved));

    private async Task LoadRestoredFileOnceAsync(SqlFileStamp? savedStamp, bool unsaved)
    {
        if (_files is null || FilePath is not { } path || !_awaitingFile)
        {
            return;
        }

        var shown = _view.WholeText;
        SqlFileOpening opening;
        try
        {
            opening = await Task.Run(
                    () => SqlFileOpening.Restored(shown, savedStamp, unsaved, () => SqlFile.TryRead(path)))
                .ConfigureAwait(true);
        }
        finally
        {
            _awaitingFile = false;
        }

        if (_work.IsClosed || path != FilePath)
        {
            return;
        }

        if (opening.Text != shown && _view.WholeText == shown)
        {
            _files.ReplaceText(opening.Text);
        }

        if (opening.Baseline is { } baseline)
        {
            _format = baseline.Format;
            _stamp = baseline.Stamp;
            _savedText = opening.BaselineUnknown ? null : baseline.Text;
        }

        IsDirty = TextDiffers();
        StateChanged?.Invoke(this, EventArgs.Empty);
        // A check asked for while the file was read found nothing to compare with, so it runs now.
        await CheckDiskOnceAsync().ConfigureAwait(true);
    }

    // The tab's text becomes the file's, dropping what was typed since.
    public async Task<bool> ReloadAsync()
    {
        var reloaded = false;
        await _work.RunAsync(async _ => reloaded = await ReloadOnceAsync().ConfigureAwait(true)).ConfigureAwait(true);
        return reloaded;
    }

    private async Task<bool> ReloadOnceAsync()
    {
        if (_files is null || FilePath is not { } path)
        {
            return false;
        }

        var shown = _view.WholeText;
        try
        {
            var read = await Task.Run(() => SqlFile.Read(path)).ConfigureAwait(true);
            // Text typed while the file was read is not thrown away for it.
            if (path != FilePath || _work.IsClosed || _view.WholeText != shown)
            {
                return false;
            }

            _files.ReplaceText(read.Text);
            Adopt(read.Format, read.Stamp, read.Text);
            return true;
        }
        catch (Exception exception) when (exception is IOException or UnauthorizedAccessException)
        {
            if (_work.IsClosed)
            {
                return false;
            }

            if (SqlFile.Stamp(path) is null)
            {
                _shownChange = (DiskChange.Gone, null);
                _files.ShowDiskChange(DiskChange.Gone);
            }
            else
            {
                await _files.ShowReloadFailedAsync(path, exception).ConfigureAwait(true);
            }

            return false;
        }
    }

    public Task CloseAsync() => _closing ??= CloseOnceAsync();

    // The run in flight stops and ends before the run, the editor and the session it uses are let go.
    private async Task CloseOnceAsync()
    {
        Live?.Close();
        Stop();
        await _work.CloseAsync().ConfigureAwait(true);
        DisposeRuns();
        _results.Clear();
        ReleaseResult();
        if (_editor is not null)
        {
            await _editor.DisposeAsync().ConfigureAwait(true);
            _editor = null;
        }

        await LeaveOldEditorAsync().ConfigureAwait(true);
        _view.CloseEditor();
        await _session.ReleaseAsync().ConfigureAwait(true);
    }

    // Safe Mode judges the text that is sent, whichever part of the editor it is; origin is null when it joins pieces.
    private async Task RunTypedAsync(string sql, int? origin)
    {
        if (string.IsNullOrWhiteSpace(sql))
        {
            return;
        }

        if (!await LiveAllowsAsync(origin, sql.Length).ConfigureAwait(true) || IsRunning || _work.IsClosed
            || !await SafeModeAllowsAsync(_session.GateRun(sql)).ConfigureAwait(true) || IsRunning || _work.IsClosed
            || !await MayReplaceResultAsync(ResultReplacement.Run).ConfigureAwait(true) || IsRunning || _work.IsClosed)
        {
            return;
        }

        _statement = sql;
        _sort = GridSort.None;
        await RunSqlAsync(sql, record: true, origin).ConfigureAwait(true);
    }

    // An explain plan asks as a run does, by what the plan would run (DatabaseSession.GateExplain).
    // With Safe Mode off the gate has nothing to confirm, and the plan can still run what somebody just changed.
    public async Task<bool> MayExplainAsync(TypedStatement statement, RunGate gate, bool runsStatement)
    {
        ArgumentNullException.ThrowIfNull(gate);
        return (!(runsStatement || gate.Confirm.Count > 0) || await LiveAllowsAsync(statement.Start, statement.Text.Length).ConfigureAwait(true))
            && await SafeModeAllowsAsync(gate).ConfigureAwait(true);
    }

    // Typed SQL only: Commit and Roll back end a transaction at every level, and a sort runs again only a read.
    private async Task<bool> SafeModeAllowsAsync(RunGate gate)
    {
        if (gate.Refused)
        {
            _view.ShowRefused();
            return false;
        }

        if (gate.Confirm.Count == 0)
        {
            return true;
        }

        _confirming = true;
        try
        {
            return await _view.ConfirmWritesAsync(gate, _session.Name).ConfigureAwait(true);
        }
        finally
        {
            _confirming = false;
        }
    }

    // Record: a run the user typed, which the history keeps; a sort and Commit or Roll back are not.
    private Task<bool> RunSqlAsync(string sql, bool record, int? origin = null) =>
        _work.RunAsync(token => RunOnEditorAsync(sql, record, origin, token));

    private async Task RunOnEditorAsync(string sql, bool record, int? origin, CancellationToken cancellationToken)
    {
        HistoryRun? ran = null;
        // The run replaces the rows the result's edits name, which were asked about first.
        ReleaseResult();
        RunEnd? ended = null;
        var catalogChanged = false;
        var began = Stopwatch.GetTimestamp();
        SetRunning(true);
        try
        {
            // Text that was never sent is not the shown rows' own, which a sort would run and a share would name.
            var statement = _statement;
            _statement = null;
            if (record)
            {
                LastFailure = null;
            }

            if (await ReadyEditorAsync(cancellationToken).ConfigureAwait(true) is not { } editor)
            {
                return;
            }

            _statement = statement;
            DisposeRuns();

            var startedAt = DateTimeOffset.Now;
            var started = Stopwatch.GetTimestamp();
            // Where the run begins, before a typed USE moves the editor.
            var ranIn = editor.Database ?? ShownDatabase;
            var settings = _settings();
            _run = editor.Run(sql, RunOptions(settings), cancellationToken);
            await _results.ShowRunAsync(_run, _sort, int.MaxValue, settings.ResultSetsKeptPerRun, cancellationToken)
                .ConfigureAwait(true);
            if (!_work.IsClosed)
            {
                var lossTold = false;
                if (editor.Loss is { } loss && _results.Outcome is QueryOutcome.Failed dropped)
                {
                    _view.ShowRunLost(dropped.Error, loss);
                    lossTold = true;
                }

                if (origin is { } start
                    && _results.Outcome is QueryOutcome.Failed { Error.Server.Position: { } position }
                    && ErrorOffset(start, sql, position) is { } offset)
                {
                    _view.ShowErrorPosition(offset);
                }

                if (record)
                {
                    ran = Ran(sql, startedAt, Stopwatch.GetElapsedTime(started), ranIn);
                    ended = Ended(Stopwatch.GetElapsedTime(began));
                    LastFailure = _results.Outcome is QueryOutcome.Failed failed
                        ? new RunFailure(sql, _view.WordError(failed.Error))
                        : null;
                }

                await AfterRunAsync(lossTold).ConfigureAwait(true);
                // Typed text can hold several statements, and the ones before a failure stay; a commit that fails keeps none.
                catalogChanged = ChangedCatalog(sql, typed: record) && (record || _results.Outcome is not QueryOutcome.Failed);
                await BindResultAsync(sql, cancellationToken).ConfigureAwait(true);
            }
        }
        catch (TableProException exception)
        {
            if (!_work.IsClosed)
            {
                _results.ShowError(exception.Error);
                ended = record
                    ? new RunEnd(Stopwatch.GetElapsedTime(began), false, _view.WordError(exception.Error), null, null)
                    : null;
            }
        }
        finally
        {
            SetRunning(false);
            await LookForLossAsync().ConfigureAwait(true);
        }

        if (ended is not null && !_work.IsClosed)
        {
            RunEnded?.Invoke(this, ended);
        }

        if (catalogChanged && !_work.IsClosed)
        {
            CatalogChanged?.Invoke(this, EventArgs.Empty);
        }

        // After the tab is idle, and inside its work, so a close waits for the write before the session goes.
        if (ran is not null && _history is { } history && !_work.IsClosed)
        {
            try
            {
                await history.RecordAsync(ran).ConfigureAwait(true);
            }
            catch (TableProException)
            {
                // The run's result stands whether or not the history kept it.
            }
        }
    }

    // Null when the run must not go ahead: the tab first says what went, or goes, with its connection, or a Stop or a
    // close ended it.
    private async Task<ITabEditor?> ReadyEditorAsync(CancellationToken cancellationToken)
    {
        using var stop = CancellationTokenSource.CreateLinkedTokenSource(cancellationToken);
        _readying = stop;
        try
        {
            await ReleaseLostEditorAsync().ConfigureAwait(true);
            if (_work.IsClosed)
            {
                return null;
            }

            if (_untold is { } loss)
            {
                _untold = null;
                _view.ShowSessionLost(loss);
                return null;
            }

            if (_leaving is { Told: false } leaving)
            {
                _leaving = leaving with { Told = true };
                _view.ShowSessionLeft(ShownDatabase ?? string.Empty, leaving.Editor.Held);
                return null;
            }

            if (_editor is null && !stop.IsCancellationRequested)
            {
                await OpenEditorAsync(stop.Token).ConfigureAwait(true);
            }

            return _work.IsClosed || stop.IsCancellationRequested ? null : _editor;
        }
        catch (OperationCanceledException) when (!_work.IsClosed && stop.IsCancellationRequested)
        {
            return null;
        }
        finally
        {
            _readying = null;
        }
    }

    // An editor that opens as the tab closes stays in _editor, which the close disposes.
    private async Task OpenEditorAsync(CancellationToken cancellationToken)
    {
        var opening = Database;
        // Run elsewhere, the text would make its objects in the wrong database, so the core refuses the open.
        var opened = await _session.OpenEditorAsync(Database, cancellationToken).ConfigureAwait(true);
        if (_leaving is not null && cancellationToken.IsCancellationRequested)
        {
            // Stopped too late to end the open: the move is not made, so the old connection stays.
            await opened.DisposeAsync().ConfigureAwait(true);
            return;
        }

        _editor = opened;
        _ = WatchLossAsync(opened);
        if (opening is null)
        {
            _home ??= opened.Database;
        }

        await LeaveOldEditorAsync().ConfigureAwait(true);
    }

    // Closing the editor ends the wait, so each one is watched for as long as it is open.
    private async Task WatchLossAsync(ITabEditor editor)
    {
        try
        {
            await editor.WaitForLossAsync().ConfigureAwait(true);
        }
        catch (Exception end) when (end is OperationCanceledException or ObjectDisposedException or TableProException)
        {
            return;
        }

        await LookForLossAsync().ConfigureAwait(true);
    }

    // A run or a move still uses the editor, so each looks again once it has ended.
    private Task<bool> LookForLossAsync() => _work.RunAsync(async _ =>
    {
        if (!IsRunning && !_switching && await ReleaseLostEditorAsync().ConfigureAwait(true))
        {
            StateChanged?.Invoke(this, EventArgs.Empty);
        }
    });

    // The sets the pane shows stay readable once their run is let go.
    private void DisposeRuns()
    {
        _run?.Dispose();
        _run = null;
        _scriptRun?.Dispose();
        _scriptRun = null;
    }

    private bool RollsBackTheOpenTransaction(string text) =>
        _stopsAtError && WorkspaceNotices.Holds(Transaction)
        && (text.Contains(ForeignKeysOff, StringComparison.Ordinal) || text.Contains(UndoesItself, StringComparison.Ordinal));

    // Each batch is judged on its own, as the Linux app judges the batches it sends: Read-Only keeps the writes back
    // and runs the rest, and nothing is opened for a script it keeps back whole.
    private async Task RunScriptAsync(string text, ScriptPlan plan)
    {
        if (plan.Batches.All(planned => planned.Batch.Refused))
        {
            _view.ShowRefused();
            return;
        }

        if (!await LiveAllowsAsync(null, 0).ConfigureAwait(true) || IsRunning || _work.IsClosed
            || !await SafeModeAllowsAsync(new RunGate(false, plan.Confirm, plan.Destructive)).ConfigureAwait(true)
            || IsRunning || _work.IsClosed
            || !await MayReplaceResultAsync(ResultReplacement.Run).ConfigureAwait(true) || IsRunning || _work.IsClosed)
        {
            return;
        }

        // A script's rows are never read again by running it, which would repeat its writes.
        _statement = null;
        _sort = GridSort.None;
        await _work.RunAsync(token => RunScriptOnEditorAsync(text, plan, token)).ConfigureAwait(true);
    }

    private async Task RunScriptOnEditorAsync(string text, ScriptPlan plan, CancellationToken cancellationToken)
    {
        HistoryRun? ran = null;
        ReleaseResult();
        RunEnd? ended = null;
        var catalogChanged = false;
        var began = Stopwatch.GetTimestamp();
        SetRunning(true);
        try
        {
            LastFailure = null;
            if (await ReadyEditorAsync(cancellationToken).ConfigureAwait(true) is not { } editor)
            {
                return;
            }

            DisposeRuns();
            var startedAt = DateTimeOffset.Now;
            var started = Stopwatch.GetTimestamp();
            // Where the script begins, before a USE in it moves the editor.
            var ranIn = editor.Database ?? ShownDatabase;
            var settings = _settings();
            var log = new ScriptLog(text, plan.Batches, plan.Warnings, settings.ResultSetsKeptPerRun);
            _scriptRun = editor.RunScript(
                [.. plan.Batches.Select(planned => planned.Batch)],
                _stopsAtError ? BatchErrorPolicy.StopScript : settings.BatchErrorPolicyFor(plan.Policy),
                RunOptions(settings),
                cancellationToken);
            await _results.ShowScriptAsync(_scriptRun, log, cancellationToken).ConfigureAwait(true);
            if (!_work.IsClosed)
            {
                var failure = log.FirstFailure;
                if (failure is not null && log.ErrorOffset(failure) is { } offset)
                {
                    _view.ShowErrorPosition(offset);
                }

                ran = Ran(text, startedAt, Stopwatch.GetElapsedTime(started), ranIn);
                ended = Ended(Stopwatch.GetElapsedTime(began));
                LastFailure = failure is { Batch: { } batch, Entry: ScriptEntry.Failed failed }
                    && log.Statement(batch) is { } statement
                    ? new RunFailure(statement, _view.WordError(failed.Error))
                    : null;
                var held = WorkspaceNotices.Holds(_results.Transaction);
                await AfterRunAsync(log.LossTold).ConfigureAwait(true);
                var undone = (failure is not null || _results.Outcome is not QueryOutcome.Completed)
                    && await UndoUnfinishedAsync(editor, plan, held, cancellationToken).ConfigureAwait(true);
                // One that stopped can have made some of its changes.
                catalogChanged = ChangedCatalog(text, typed: true) && !undone;

                if (_resultView is not null && !_work.IsClosed && _results.ResultSetCount > 0)
                {
                    ReleaseResult(ResultEditBlock.Script);
                }
            }
        }
        catch (TableProException exception)
        {
            if (!_work.IsClosed)
            {
                _results.ShowError(exception.Error);
                ended = new RunEnd(Stopwatch.GetElapsedTime(began), false, _view.WordError(exception.Error), null, null);
            }
        }
        finally
        {
            SetRunning(false);
            await LookForLossAsync().ConfigureAwait(true);
        }

        if (ended is not null && !_work.IsClosed)
        {
            RunEnded?.Invoke(this, ended);
        }

        if (catalogChanged && !_work.IsClosed)
        {
            CatalogChanged?.Invoke(this, EventArgs.Empty);
        }

        if (ran is not null && _history is { } history && !_work.IsClosed)
        {
            try
            {
                await history.RecordAsync(ran).ConfigureAwait(true);
            }
            catch (TableProException)
            {
                // The run's result stands whether or not the history kept it.
            }
        }
    }

    // The sidebar reads on another connection, which sees what a transaction did only once it commits. A COMMIT typed
    // here counts as a change, and the tab's own Commit only if the transaction made one.
    private bool ChangedCatalog(string sql, bool typed)
    {
        var changes = _session.ChangesCatalog(sql);
        if (WorkspaceNotices.Holds(Transaction))
        {
            _catalogWaits |= changes;
            return false;
        }

        var shows = changes && (typed || _catalogWaits);
        _catalogWaits = false;
        return shows;
    }

    // A script that stopped halfway would leave its settings for what runs here next. These are the ones a connection
    // opens with (core/crates/drivers/sqlite/src/open.rs). True where that rolled its changes back.
    private async Task<bool> UndoUnfinishedAsync(
        ITabEditor editor, ScriptPlan plan, bool held, CancellationToken cancellationToken)
    {
        if (!_stopsAtError || !ReferenceEquals(_editor, editor)
            || !plan.Batches.Any(planned => planned.Batch.Text.Contains(ForeignKeysOff, StringComparison.Ordinal)))
        {
            return false;
        }

        using var undo = editor.RunScript(
            [
                new ScriptBatch("ROLLBACK"),
                new ScriptBatch("PRAGMA foreign_keys = ON"),
                new ScriptBatch("PRAGMA legacy_alter_table = OFF"),
            ],
            BatchErrorPolicy.ContinueNextBatch,
            RunOptions(_settings()),
            cancellationToken);
        // The ROLLBACK fails where SQLite or the script had already rolled back, so the state says whether one is open.
        var settingsBack = 0;
        ScriptEvent.Finished? end = null;
        await foreach (var step in undo.ReadEventsAsync(cancellationToken).ConfigureAwait(true))
        {
            settingsBack += step is ScriptEvent.Batch { BatchIndex: > 0, Verdict: BatchVerdict.Completed } ? 1 : 0;
            end = step as ScriptEvent.Finished;
        }

        if (end is not { Lost: false } || _work.IsClosed)
        {
            return false;
        }

        ShowTransaction(end.Transaction);
        // SQLite ignores the foreign key setting inside a transaction, and says nothing.
        if (settingsBack < 2 || end.Transaction is not TransactionState.Idle)
        {
            _view.ShowScriptNotUndone();
        }
        else if (held)
        {
            _view.ShowScriptUndone();
        }

        return held && end.Transaction is TransactionState.Idle;
    }

    // As the Linux app keeps a run: a timeout is a failure, and a run with no end is not kept.
    private HistoryRun? Ran(string sql, DateTimeOffset startedAt, TimeSpan waited, string? database)
    {
        if (_history is null)
        {
            return null;
        }

        var outcome = _results.Outcome;
        HistoryOutcome? kept = outcome switch
        {
            QueryOutcome.Completed => HistoryOutcome.Succeeded.Instance,
            QueryOutcome.Failed failed => new HistoryOutcome.Failed(_view.WordError(failed.Error)),
            QueryOutcome.TimedOut => new HistoryOutcome.Failed(_view.TimedOutMessage),
            QueryOutcome.Cancelled => HistoryOutcome.Cancelled.Instance,
            _ => null,
        };
        if (kept is null)
        {
            return null;
        }

        // The time the results pane showed, where the core gave one.
        var duration = outcome is QueryOutcome.Completed completed ? completed.Elapsed : waited;
        return new HistoryRun(sql, startedAt, duration, _results.RowsAffected, kept, database);
    }

    // A run with no end, as one whose connection dropped, has no outcome to tell.
    private RunEnd? Ended(TimeSpan waited) => _results.Outcome is not { } outcome
        ? null
        : new RunEnd(
            waited,
            outcome is QueryOutcome.Cancelled,
            outcome switch
            {
                QueryOutcome.Failed failed => _view.WordError(failed.Error),
                QueryOutcome.TimedOut => _view.TimedOutMessage,
                _ => null,
            },
            _results.ResultSetCount > 0 ? _results.RowCount : null,
            _results.RowsAffected);

    private static QueryOptions RunOptions(AppSettings settings) => new(
        settings.RowLimit,
        settings.QueryTimeoutSeconds > 0 ? TimeSpan.FromSeconds(settings.QueryTimeoutSeconds) : null);

    private async Task AfterRunAsync(bool lossTold)
    {
        if (await ReleaseLostEditorAsync(lossTold).ConfigureAwait(true))
        {
            return;
        }

        // A typed USE moved the editor, so the tab runs there from now on.
        if (_editor?.Database is { } now)
        {
            SetDatabase(now);
        }

        var state = _results.Transaction == TransactionState.Unknown ? Transaction : _results.Transaction;
        ShowTransaction(WorkspaceNotices.Holds(state) ? state : TransactionState.Idle);
    }

    private async Task LeaveOldEditorAsync()
    {
        if (_leaving is { } leaving)
        {
            _leaving = null;
            await leaving.Editor.DisposeAsync().ConfigureAwait(true);
        }
    }

    // The next run may open a new connection, but not before the tab said what went with this one.
    private async Task<bool> ReleaseLostEditorAsync(bool told = false)
    {
        // Told, it stays until the move is made: going back to it still has to say what it lost.
        if (_leaving is { Told: false, Editor.Loss: { } gone })
        {
            _untold = gone.HeldNothing ? _untold : gone;
            await LeaveOldEditorAsync().ConfigureAwait(true);
        }

        if (_editor is not { Loss: { } loss } lost)
        {
            return false;
        }

        _editor = null;
        if (!told && !loss.HeldNothing)
        {
            _untold = loss;
        }

        ShowTransaction(TransactionState.Idle);
        await lost.DisposeAsync().ConfigureAwait(true);
        return true;
    }

    private void ShowTransaction(TransactionState state)
    {
        var changed = state != Transaction;
        Transaction = state;
        // Rolling back keeps nothing, so it is the way out at every safe mode; a read-only connection commits nothing.
        var canCommit = WorkspaceNotices.Holds(state) && state != TransactionState.Failed && !_session.IsReadOnly;
        _view.ShowTransaction(state, changed, canCommit);
    }

    // Run as typed SQL is, so the results and the bar follow it, as the Linux app ends one.
    private async Task EndTransactionAsync(bool commit)
    {
        if (IsRunning || IsSavingRows || _editor is null
            || !await MayReplaceResultAsync(ResultReplacement.Run).ConfigureAwait(true) || IsRunning)
        {
            return;
        }

        _statement = null;
        await RunSqlAsync(WorkspaceNotices.EndTransaction(_dataModel, commit), record: false).ConfigureAwait(true);
    }

    private void SetRunning(bool running)
    {
        IsRunning = running;
        _view.ShowRunning(running);
        StateChanged?.Invoke(this, EventArgs.Empty);
    }

    private string? Kept(string? database) =>
        string.IsNullOrEmpty(database) || database == _session.Database ? null : database;

    // A switch the user picked leaves the rows shown from the database before, so a sort orders them where they are;
    // a database a run itself moved to is where its own rows came from.
    private void SetDatabase(string? database, bool switched = false)
    {
        var kept = Kept(database);
        if (kept != Database)
        {
            Database = kept;
            if (switched)
            {
                _statement = null;
                // The rows shown came from the database before, which a save would read again in this one.
                if (_editing is not null)
                {
                    ReleaseResult(ResultEditBlock.RunAgain);
                }
            }

            StateChanged?.Invoke(this, EventArgs.Empty);
        }
    }

    private async Task MoveEditorAsync(string database, CancellationToken cancellationToken)
    {
        if (_leaving is { } leaving)
        {
            var back = database == leaving.Database;
            _editor = back ? leaving.Editor : null;
            _leaving = back ? null : leaving with { Told = false };
            SetDatabase(database, switched: true);
            return;
        }

        if (await ReleaseLostEditorAsync().ConfigureAwait(true) || _editor is not { } editor)
        {
            SetDatabase(database, switched: true);
            return;
        }

        try
        {
            await editor.UseDatabaseAsync(database, cancellationToken).ConfigureAwait(true);
            SetDatabase(editor.Database ?? database, switched: true);
        }
        catch (TableProException exception) when (IsUnsupported(exception.Error))
        {
            // The engine binds a connection to its database, so the next run opens one there.
            _editor = null;
            if (editor.Held.Count > 0)
            {
                _leaving = new LeavingEditor(editor, editor.Database ?? ShownDatabase, Told: false);
            }
            else
            {
                await editor.DisposeAsync().ConfigureAwait(true);
            }

            SetDatabase(database, switched: true);
        }
        catch (TableProException exception)
        {
            if (!_work.IsClosed)
            {
                _results.ShowError(exception.Error);
            }
        }
    }

    private static bool IsUnsupported(CoreError error) =>
        error.Code == "driver.unsupported" || error.Codes.Contains("driver.unsupported");

    // A save already writing ends first, and text typed since is saved after it, so a Save never joins an older one.
    private async Task<bool> Saving(bool saveAs)
    {
        var waited = false;
        var team = TeamQuery;
        while (_saving is { IsCompleted: false } pending)
        {
            waited = true;
            await pending.ConfigureAwait(true);
        }

        // The save before this one kept the text as a new query, so there is nothing left to save here.
        if (waited && !saveAs && team is not null && TeamQuery is null)
        {
            return true;
        }

        if (waited && !saveAs && (FilePath is null ? TeamQuery is not null && !TeamUnsaved : !TextDiffers()))
        {
            return true;
        }

        var saving = SaveWithinWorkAsync(saveAs);
        _saving = saving;
        return await saving.ConfigureAwait(true);
    }

    // Inside the tab's work, so a close waits for the file to be written before the tab goes.
    private async Task<bool> SaveWithinWorkAsync(bool saveAs)
    {
        var saved = false;
        await _work.RunAsync(async _ => saved = await SaveOnceAsync(saveAs).ConfigureAwait(true)).ConfigureAwait(true);
        return saved;
    }

    private async Task<bool> SaveOnceAsync(bool saveAs)
    {
        if (_files is null)
        {
            return false;
        }

        if (!saveAs && TeamQuery is { } origin && _teams is { } teams && _teamView is { } teamView)
        {
            return await SaveTeamQueryAsync(origin, teams, teamView).ConfigureAwait(true);
        }

        if (saveAs || FilePath is not { } path || SqlFile.Stamp(path) is not { } seen)
        {
            return await SaveAsNewAsync(_files).ConfigureAwait(true);
        }

        var overwrites = false;
        if (seen != _stamp && await ChangedOnDiskAsync(path).ConfigureAwait(true))
        {
            switch (await _files.AskSaveOverChangeAsync(path).ConfigureAwait(true))
            {
                case SaveOverChange.Overwrite:
                    overwrites = true;
                    break;
                case SaveOverChange.Reload:
                    await ReloadAsync().ConfigureAwait(true);
                    return false;
                default:
                    return false;
            }
        }

        // The version compared or asked about, so one written since is not overwritten.
        return await WriteAsync(_files, path, _format, overwrites ? seen : _stamp).ConfigureAwait(true);
    }

    // Save As writes UTF-8, and the tab keeps saving the new file that way.
    private async Task<bool> SaveAsNewAsync(IQueryFileView files)
    {
        var folder = FilePath is { } path ? Path.GetDirectoryName(path) : null;
        var picked = await files.PickSavePathAsync(SuggestedFileName(), folder).ConfigureAwait(true);
        return picked is not null && await WriteAsync(files, picked, SqlFileFormat.Utf8).ConfigureAwait(true);
    }

    private string SuggestedFileName()
    {
        if (FilePath is { } path)
        {
            return Path.GetFileName(path);
        }

        var invalid = Path.GetInvalidFileNameChars();
        var name = string.Concat(Title.Select(character => invalid.Contains(character) ? '_' : character));
        // A name typed with its extension is not given a second one.
        return SqlExtensions.Any(extension => name.EndsWith(extension, StringComparison.OrdinalIgnoreCase))
            ? name
            : name + ".sql";
    }

    private async Task<bool> WriteAsync(
        IQueryFileView files, string path, SqlFileFormat format, SqlFileStamp? replaces = null)
    {
        var text = _view.WholeText;
        try
        {
            var stamp = await Task.Run(() => SqlFile.Write(path, text, format, replaces)).ConfigureAwait(true);
            FilePath = path;
            AutomaticTitle = Path.GetFileName(path);
            // The file's name takes over from a typed one, as a file tab is always named for its file.
            CustomTitle = null;
            TeamQuery = null;
            Live?.Leave();
            Adopt(format, stamp, text);
            FileSaved?.Invoke(this, path);
            return true;
        }
        catch (Exception exception) when (exception is IOException or UnauthorizedAccessException)
        {
            await files.ShowSaveFailedAsync(path, exception).ConfigureAwait(true);
            return false;
        }
    }

    // The file as read or written now is the one the tab's text is measured against.
    private void Adopt(SqlFileFormat format, SqlFileStamp stamp, string text)
    {
        _format = format;
        _stamp = stamp;
        _savedText = text;
        _shownChange = null;
        _dismissedChange = null;
        _files?.ShowDiskChange(DiskChange.None);
        IsDirty = TextDiffers();
        StateChanged?.Invoke(this, EventArgs.Empty);
    }

    // A newer time alone, as a checkout that wrote the same text leaves, is no change.
    private async Task<bool> ChangedOnDiskAsync(string path)
    {
        try
        {
            var read = await Task.Run(() => SqlFile.Read(path)).ConfigureAwait(true);
            if (read.Text != _savedText)
            {
                return true;
            }

            if (path == FilePath)
            {
                _format = read.Format;
                _stamp = read.Stamp;
            }

            return false;
        }
        catch (Exception exception) when (exception is IOException or UnauthorizedAccessException)
        {
            return true;
        }
    }

    private bool TextDiffers() => _view.WholeText != _savedText;

    private void UpdateDirty()
    {
        var dirty = FilePath is null ? TeamUnsaved : TextDiffers();
        if (dirty != IsDirty)
        {
            IsDirty = dirty;
            StateChanged?.Invoke(this, EventArgs.Empty);
        }
    }

    private async Task SortHeldRowsAsync(GridSort sort, CancellationToken cancellationToken)
    {
        _sorting = true;
        try
        {
            if (await _results.SortHeldRowsAsync(sort, cancellationToken).ConfigureAwait(true))
            {
                _sort = sort;
                _view.ShowSortedHeld(_results.ShownRowCount);
            }
            else
            {
                _results.Sort = _sort;
            }
        }
        catch (TableProException exception)
        {
            _results.Sort = _sort;
            _results.ShowError(exception.Error);
        }
        finally
        {
            _sorting = false;
            // A sorted copy bound while the sort ran was shown as not taking edits.
            ResultEditsChanged();
        }
    }

    private string? SortedQuery(string sql, IReadOnlyList<string> columns, int column, bool ascending)
    {
        try
        {
            return _session.SortedQuery(sql, columns, column, ascending);
        }
        catch (TableProException)
        {
            return null;
        }
    }
}
