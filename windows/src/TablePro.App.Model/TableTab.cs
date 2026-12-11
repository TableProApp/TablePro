using TablePro.DataGrid.Model;
using TablePro.Interop;
using GridCopy = TablePro.Interop.GridCopy;

namespace TablePro.App.Model;

public enum ReloadReason
{
    Refresh,
    Sort,
    Page,
    PageSize,
    Filter,
}

public enum SaveBeforeClose
{
    Save,
    DontSave,
    Cancel,
}

// Set value's choices; CanSetValue says which a cell takes.
public enum CellValueKind
{
    Empty,
    Null,
    Default,
}

// The open editor's cell and text, which a commit would keep; Row counts the page's rows, then the new ones.
public sealed record CellDraft(int Row, int Column, string Text);

// One column of a row as the details pane shows it: what the cell holds now, its pending edit included. Text is null
// for NULL and for DEFAULT; a value too long to show whole is cut, and then not edited here.
public sealed record RowField(
    int Column,
    string Name,
    string TypeName,
    string? Text,
    bool TextCut,
    bool IsDefault,
    bool IsEdited,
    bool CanEdit)
{
    public bool IsNull => Text is null && !IsDefault;
}

// The run that read the page shown, which the status words with the page.
public readonly record struct PageRun(long Milliseconds, bool Truncated);

// Why an edit did not open or was not kept, which the view words.
public abstract record EditRefusal
{
    private EditRefusal()
    {
    }

    // Between pages, running or saving: the grid takes no edit then, and nothing is said.
    public sealed record Busy : EditRefusal
    {
        public static Busy Instance { get; } = new();
    }

    public sealed record TableLocked(EditLock Lock) : EditRefusal;

    // A value the column cannot take back, as bytes, or a column the server computes.
    public sealed record CellLocked : EditRefusal
    {
        public static CellLocked Instance { get; } = new();
    }

    public sealed record RowDeleted : EditRefusal
    {
        public static RowDeleted Instance { get; } = new();
    }

    // The last save may have been written, so another waits for a reload or a discard.
    public sealed record SaveBlocked : EditRefusal
    {
        public static SaveBlocked Instance { get; } = new();
    }

    public sealed record Invalid(CoreError Failure) : EditRefusal;

    // A query result the app refuses before it asks the core, as one read inside a transaction.
    public sealed record ResultBlocked(ResultEditBlock Block) : EditRefusal;

    // A row whose values were read as text that may not name them, so a copy could change them.
    public sealed record NotCopyable : EditRefusal
    {
        public static NotCopyable Instance { get; } = new();
    }
}

// What a table tab shows and asks; the view words the pager from the tab's Page.
public interface ITableTabView
{
    void ShowRunning(bool running);

    void UpdatePager();

    // Asked first, as macOS asks: a large table on one page takes a lot of memory.
    Task<bool> ConfirmAllRowsAsync(long total);

    // The edits, or what may be edited, changed.
    void ShowEdits();

    void ShowSaving(bool saving);

    void ShowEditRefusal(EditRefusal refusal);

    void ShowSaveCancelled();

    // The grid has an editor open, whose text counts as a change until it is kept or cancelled.
    bool HasOpenEdit { get; }

    // The open editor's text where it differs from what it opened with; null otherwise.
    CellDraft? OpenDraft { get; }

    // Writes the session file at once, the edits marked uncertain; a write the file refuses is logged, never thrown.
    void WriteSessionNow();

    // The grid's open editor keeps its text first; false when the text was refused and the editor stays open.
    bool CommitOpenEdit();

    // A confirmed Discard drops what is still typed and not kept, a refused value included.
    void DiscardOpenEdit();

    void FocusRow(int row);

    Task<bool> ConfirmDiscardForReloadAsync(ReloadReason reason);

    Task<bool> ConfirmDiscardAsync();

    // Without Save when offerSave is off, as when the connection is being made read only.
    Task<SaveBeforeClose> AskSaveBeforeCloseAsync(string tab, bool offerSave);

    // A structure change reads the rows again, so the rows' pending edits are saved or dropped before it runs.
    Task<SaveBeforeClose> AskSaveRowsBeforeStructureAsync(string tab);

    // The filter followed a structure change: a renamed column's rules took its new name and a dropped one's went.
    void ShowFilterFollowed();

    Task<bool> ConfirmDeleteAsync(string table, int rows);

    Task<bool> ConfirmSaveAsync(string connection, IReadOnlyList<PlannedStatement> statements);

    // A failure takes the place of the statements when the edits cannot be planned.
    Task ShowPreviewAsync(IReadOnlyList<PlannedStatement> statements, CoreError? failure);

    Task ShowSaveFailedAsync(CoreError failure, bool incomplete);

    // Each pasted row becomes a pending row, so a large paste asks first.
    Task<bool> ConfirmPasteAsync(long rows);

    // The rows and their edits stay as they are.
    void ShowStructureFailed(CoreError failure);

    // Without the columns and their operators the filter bar has nothing to offer.
    void ShowFilterChoicesFailed(CoreError failure);

    // The details pane's table figures could not be read; the rows stay as they are.
    void ShowTableInfoFailed(CoreError failure);

    // Recovered changes back and waiting, and whether Save waits for a reload or a discard; all empty hides it.
    void ShowRecovered(int restored, int waiting, bool saveBlocked);
}

// A sort and a filter are the page's ORDER BY and WHERE, so they order and pick from the whole table.
public sealed class TableTab : IWorkspaceTab, IRowsClipboard
{
    private readonly ITabSession _session;
    private readonly ITableTabView _view;
    private readonly IResultsView _results;
    private readonly Func<AppSettings> _settings;
    private readonly TabWork _work = new();
    private readonly KeptRead<TableStructure> _structure;
    private readonly KeptRead<FilterChoices> _choices;
    private readonly KeptRead<TableInfo> _info;
    private readonly ITableFilters? _filters;

    // Where each page of a server-paged table resumes, by its offset: a paging state only goes forward.
    private readonly Dictionary<long, IPageResume> _resumes = [];
    private ITableEditor? _tableEditor;
    private TableDesign? _design;
    private Task<TableDesign?>? _openingDesign;

    // Set while a structure save refreshes the rows, whose read finds the design already current.
    private bool _structureSaved;
    private bool _reopenTableEditor;
    private Task? _closing;
    private ITabRun? _run;
    private GridSort _sort = GridSort.None;

    // The page read in flight, which a structure save waits for before it reads the rows again.
    private Task _loading = Task.CompletedTask;
    private GridSort _shownSort = GridSort.None;

    // The filter the rows shown were read with, which a refused filter goes back to.
    private TableFilter? _shownFilter;
    private TablePage _page;

    // The size this tab was given, as macOS keeps one per table tab; without one, Settings decides.
    private int? _chosenSize;
    private CancellationTokenSource? _counting;

    // Count rows started the count in flight, which then shows as running rather than hides.
    private bool _countAsked;

    // The estimate held the count back for the filter shown; only a read that counts again asks it again.
    private bool _countHeldBack;

    // A restored tab reads nothing until it first shows; any read before that counts as its first show.
    private bool _shown;

    // The set the edits name rows of, which the core reads each key and stored value from.
    private ResultSet? _editsRows;

    // Read once a page shows and again after a refresh; a read that fails leaves the grid's menu without references.
    private ITableKeys? _keys;
    private bool _keysStale = true;
    private bool _readingKeys;
    private int _keysVersion;
    private EditLock? _pageLock;
    private bool _saveBlocked;
    private Task<bool> _save = Task.FromResult(true);

    // The block came from recovered changes, so the notice that says so goes with it.
    private bool _recoveredBlock;

    // Changes the app ended holding without a close that no page has taken yet; each page read tries them again.
    private SavedEdits? _recovered;

    public TableTab(
        ITabSession session,
        ITableTabView view,
        IResultsView results,
        TableName table,
        ObjectKind kind,
        Func<AppSettings> settings,
        SessionTab? restore = null,
        ITableFilters? filters = null)
    {
        ArgumentNullException.ThrowIfNull(session);
        ArgumentNullException.ThrowIfNull(view);
        ArgumentNullException.ThrowIfNull(results);
        ArgumentNullException.ThrowIfNull(table);
        ArgumentNullException.ThrowIfNull(settings);
        _session = session;
        _view = view;
        _results = results;
        _settings = settings;
        Table = table;
        ObjectKind = kind;
        _chosenSize = restore?.PageSize is { } size ? Math.Clamp(size, 1, TablePage.LargestSize) : null;
        // Read once: a later change of the setting is for new tabs, not this one.
        WrapsText = restore?.WrapText ?? settings().GridWrapText;
        var first = TablePage.First(PageSize);
        _page = first.At((restore?.Offset ?? 0) / first.Size * first.Size);
        _filters = filters;
        // A restored filter stays until the user changes it, even when the first read refuses it. A table opened again
        // reads with the filter it last had, as macOS restores and applies it.
        Filter = restore is null ? filters?.Recall(table) : restore.Filter?.ToFilter();
        _shownFilter = Filter;
        _recovered = restore?.Edits is { Changes: > 0 } recovered ? recovered : null;
        _structure = new KeptRead<TableStructure>(
            _work,
            token => _session.GetStructureAsync(Table, ObjectKind, token),
            _view.ShowStructureFailed);
        _choices = new KeptRead<FilterChoices>(
            _work,
            token => _session.GetFilterChoicesAsync(Table, token),
            _view.ShowFilterChoicesFailed);
        _info = new KeptRead<TableInfo>(
            _work,
            token => _session.GetTableInfoAsync(Table, token),
            _view.ShowTableInfoFailed);
        _results.ShownSetChanged += OnShownSetChanged;
    }

    public event EventHandler? StateChanged;

    // The grid shows another set: a page arrived, or the tab let go of its rows.
    public event EventHandler? ShownRowsChanged;

    public TableName Table { get; }

    // What the structure is read as: a table, a view or another object with rows.
    public ObjectKind ObjectKind { get; }

    public string Title => Table.Name;

    public TabKind Kind => TabKind.Table;

    public bool IsRunning { get; private set; }

    public bool IsSaving { get; private set; }

    public bool IsClosed => _work.IsClosed;

    // A page is read on one of the session's pooled connections, and a save commits before it returns.
    public TransactionState Transaction => TransactionState.Idle;

    // The filter the rows shown were read with; null reads the whole table.
    public TableFilter? Filter { get; private set; }

    // Null until LoadFilterChoicesAsync has read them.
    public FilterChoices? FilterChoices => _choices.Value;

    // Null until LoadStructureAsync has read it.
    public TableStructure? Structure => _structure.Value;

    // The details pane's figures, read when it first shows them and again after a refresh.
    public TableInfo? Info => _info.Value;

    // Asked of the session each time, so the pane shows the server a reconnect reached.
    public ServerIdentity? Server => _session.Server;

    public TablePage Page => _page;

    // Null until a run has read the page; a count that arrives later adds the total, as on macOS.
    public PageRun? Finished { get; private set; }

    public bool IsCounting => _counting is not null;

    // Only an exact total pages to the end, and only where the engine seeks; one the tab runs by itself is on its way.
    public bool OffersCount =>
        _page.CanSeek && _page.Total is null && _page.IsPaged && (_counting is null || _countAsked);

    public bool CanCountRows => OffersCount && !IsCounting && !IsRunning && !IsSaving && !_work.IsClosed;

    // The rows of the page shown, which are what an edit of the page changes.
    public ResultSet? ShownRows => _results.ShownSet;

    public int PageSize => _chosenSize ?? _settings().PageSize;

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

    // The page's pending changes, made anew for each page read.
    public TableEdits? Edits { get; private set; }

    // An open editor counts, so Save takes it and every close asks; both keep its text first. So does a structure draft.
    public bool HasUnsavedChanges => RowsHaveChanges || _design is { HasChanges: true };

    private bool RowsHaveChanges => Edits is { HasChanges: true } || (Edits is not null && _view.HasOpenEdit);

    // The editable structure, opened when Structure first shows on a table the connection may change.
    public TableDesign? Design => _design;

    public DesignReferences References => new(_session);

    // A view or another object with rows has no designer, and a read-only connection shows the structure as read.
    public bool OffersDesign =>
        ObjectKind is ObjectKind.Table or ObjectKind.PartitionedTable && !_session.IsReadOnly && !_work.IsClosed;

    // Opened once; a failure is the caller's to show, and the next call tries again.
    public async Task<TableDesign?> OpenDesignAsync(ITableDesignView view)
    {
        ArgumentNullException.ThrowIfNull(view);
        if (_design is not null || !OffersDesign)
        {
            return _design;
        }

        var opening = _openingDesign ??= OpenDesignOnceAsync(view);
        try
        {
            return await opening.ConfigureAwait(true);
        }
        finally
        {
            _openingDesign = null;
        }
    }

    // A structure save changes the columns the rows were read with, so the page, its editor and its keys are read again.
    // The design read the table itself as the save landed.
    public async Task StructureSavedAsync()
    {
        _structureSaved = true;
        try
        {
            // A page read that started before the change would make the refresh wait its turn and be dropped.
            await _loading.ConfigureAwait(true);
            // The sort names a column by its place, which a dropped or added column moves.
            _sort = GridSort.None;
            _shownSort = GridSort.None;
            _results.Sort = GridSort.None;
            FollowStructure();
            _structure.MarkStale();
            await RefreshAsync().ConfigureAwait(true);
        }
        finally
        {
            _structureSaved = false;
        }
    }

    // A filter on a column the change renamed or dropped would be refused on every read, so it follows the table as
    // the design read it back. A raw WHERE is the user's text and stays as typed.
    private void FollowStructure()
    {
        if (Filter is not { } filter || _design is not { SaveWaits: false } design)
        {
            return;
        }

        // A landed rename moves its rules even where a new column took the old name; after an unsure save, a rename the
        // server did not take leaves the old name standing, and its rules with it.
        var columns = design.ColumnNames().ToHashSet(StringComparer.Ordinal);
        var rules = filter.Rules
            .Select(rule => design.SavedRenames.TryGetValue(rule.Column, out var renamed)
                && columns.Contains(renamed)
                && (design.LastSaveLanded || !columns.Contains(rule.Column))
                    ? rule with { Column = renamed }
                    : rule)
            .Where(rule => columns.Contains(rule.Column))
            .ToList();
        if (rules.SequenceEqual(filter.Rules))
        {
            return;
        }

        var followed = rules.Count == 0 && string.IsNullOrWhiteSpace(filter.RawSql) ? null : filter with { Rules = rules };
        Filter = followed;
        _shownFilter = followed;
        _view.ShowFilterFollowed();
    }

    // A clean design whose table another read in the tab found changed is read again as it shows; a draft stays.
    public async Task RefreshStaleDesignAsync()
    {
        if (_design is { IsStale: true, HasChanges: false, CanEdit: true } design)
        {
            await design.ReloadAsync().ConfigureAwait(true);
        }
    }

    private async Task<TableDesign?> OpenDesignOnceAsync(ITableDesignView view)
    {
        TableDesign? opened = null;
        await _work.RunAsync(async token =>
            {
                opened = await TableDesign.OpenAsync(
                        cancel => _session.OpenTableDesignerAsync(Table, null, cancel),
                        view,
                        token)
                    .ConfigureAwait(true);
            })
            .ConfigureAwait(true);
        if (_work.IsClosed)
        {
            opened?.Dispose();
            return null;
        }

        if (opened is not null)
        {
            opened.BeforeRun = SettleRowsAsync;
            opened.AfterSave = StructureSavedAsync;
        }

        _design = opened;
        return _design;
    }

    // Row edits left against the old columns could no longer be saved as typed, so they are saved or dropped first.
    private async Task<bool> SettleRowsAsync()
    {
        await _save.ConfigureAwait(true);
        if (!_view.CommitOpenEdit())
        {
            return false;
        }

        if (!RowsHaveChanges)
        {
            return true;
        }

        switch (await _view.AskSaveRowsBeforeStructureAsync(Title).ConfigureAwait(true))
        {
            // Read again at once, since the structure change after it may be cancelled or fail.
            case SaveBeforeClose.Save:
                return await Track(SaveEditsAsync(reload: true)).ConfigureAwait(true);
            case SaveBeforeClose.DontSave:
                _view.DiscardOpenEdit();
                Unblock();
                Edits?.Discard();
                return true;
            default:
                return false;
        }
    }

    // The connection's and the table's lock now, else what locked the page when it was read.
    public EditLock? Lock => _tableEditor is { } editor ? editor.Lock ?? _pageLock : null;

    // The grid opens an editor, which a lock then refuses with its reason.
    // A structure change or its read of the table holds the rows too, since it can change the columns they edit.
    public bool AcceptsEdits =>
        Edits is not null && _tableEditor is not null && !IsRunning && !IsSaving && !StructureBusy && !_work.IsClosed;

    private bool StructureBusy => _design is { IsSaving: true } or { IsReading: true };

    public bool CanEdit => AcceptsEdits && Lock is null;

    public bool CanSave => CanEdit && RowsHaveChanges && !_saveBlocked;

    public bool CanDiscard => RowsHaveChanges && !IsRunning && !IsSaving && !StructureBusy;

    public bool CanPreview => RowsHaveChanges && _tableEditor is not null && !IsSaving && !StructureBusy;

    // The grid's own undo and redo, from the core tracker (ADR 0068); the text editor keeps its own.
    public bool CanUndoEdit => CanEdit && Edits is { CanUndo: true } && !_saveBlocked;

    public bool CanRedoEdit => CanEdit && Edits is { CanRedo: true } && !_saveBlocked;

    public void UndoEdit()
    {
        if (CanUndoEdit && _view.CommitOpenEdit())
        {
            Edits!.Undo();
        }
    }

    public void RedoEdit()
    {
        if (CanRedoEdit && _view.CommitOpenEdit())
        {
            Edits!.Redo();
        }
    }

    public int FirstColumnToFill => _tableEditor is { } editor ? EditedRows.FirstColumnToFill(editor.Columns) : 0;

    public bool Shows(string? schema, string table) =>
        string.Equals(Table.Name, table, StringComparison.Ordinal)
        && string.Equals(Table.Schema, schema, StringComparison.Ordinal);

    // A tab on the table a reference leads to that shows rows read with exactly its filter, or will on its first
    // show. One still reading may end on the rows it showed before, and one whose read failed shows none.
    public bool ShowsReference(FollowedReference.Rows reference)
    {
        ArgumentNullException.ThrowIfNull(reference);
        return !IsRunning && Table == reference.Table && TableFilters.Same(_shownFilter, reference.Filter)
            && (!_shown || _results.Outcome is QueryOutcome.Completed);
    }

    // A new table tab on the rows a reference leads to, its filter kept with the tab as one the user set.
    public static SessionTab TabFor(FollowedReference.Rows reference)
    {
        ArgumentNullException.ThrowIfNull(reference);
        return new SessionTab
        {
            Kind = TabKind.Table,
            Title = reference.Table.Name,
            Schema = reference.Table.Schema,
            Table = reference.Table.Name,
            ObjectKind = nameof(Interop.ObjectKind.Table),
            Filter = SavedFilter.From(reference.Filter),
        };
    }

    // What a cell's row leads to as the server holds the row: nothing while the page is read or saved, or on a new
    // or deleted row; and of the row's own keys, none whose cells hold a pending change, which the server has not.
    public ReferenceMenu ReferencesAt(int row, int column)
    {
        if (_keys is not { } keys || IsRunning || IsSaving || _work.IsClosed
            || column < 0 || column >= _results.Columns.Count || row < 0 || row >= _results.ShownRowCount
            || (Edits is { } shown && (shown.IsAdded(row) || shown.IsDeleted(row))))
        {
            return ReferenceMenu.None;
        }

        var rows = _results.ShownSet;
        RowReferences references;
        try
        {
            references = keys.ReferencesAt(rows, row, _results.Columns[column].Name);
        }
        catch (TableProException)
        {
            return ReferenceMenu.None;
        }

        if (Edits is { } edits)
        {
            references = references with
            {
                Referenced = [.. references.Referenced.Where(reference =>
                    !reference.Columns.Any(name => IsChanged(edits, row, name)))],
            };
        }

        return new ReferenceMenu(references, keys, rows, row);
    }

    // Built once a key is chosen. Null when the menu's page or keys are no longer the tab's, as after a reload.
    public FollowedReference? Follow(ReferenceMenu menu, RowReferenceChoice choice)
    {
        ArgumentNullException.ThrowIfNull(menu);
        ArgumentNullException.ThrowIfNull(choice);
        if (menu.Keys is not { } keys || !ReferenceEquals(keys, _keys) || !ReferenceEquals(menu.Rows, _results.ShownSet)
            || IsRunning || IsSaving || _work.IsClosed)
        {
            return null;
        }

        try
        {
            return keys.Follow(menu.Rows, menu.Row, choice);
        }
        catch (TableProException)
        {
            return null;
        }
    }

    // Recovered changes not yet put back go along, since nothing has asked about them.
    public SessionTab Snapshot() => new()
    {
        Kind = TabKind.Table,
        Title = Title,
        Schema = Table.Schema,
        Table = Table.Name,
        ObjectKind = Enum.GetName(ObjectKind),
        PageSize = _chosenSize,
        WrapText = WrapsText,
        Offset = _page.Offset > 0 ? _page.Offset : null,
        Filter = Filter is { } filter ? SavedFilter.From(filter) : null,
        Edits = _recovered,
    };

    // Recovered changes still waiting, then the ones pending now, by key; a relaunch puts them back on its page.
    public SessionTab WithPendingWork(SessionTab snapshot)
    {
        ArgumentNullException.ThrowIfNull(snapshot);
        // The open editor's text goes too, as if kept, while the grid keeps it open.
        var draft = _view.OpenDraft;
        if (Edits is not { } edits || _tableEditor is null || (!edits.HasChanges && draft is null))
        {
            return snapshot;
        }

        // A save that may have written them, or is writing them now, leaves them blocked after a relaunch as here.
        var pending = SavedEdits.From(edits, ReadStoredValues, uncertain: _saveBlocked || IsSaving, draft);
        return snapshot with { Edits = SavedEdits.Join(_recovered, pending) };
    }

    // Recovered changes no page has taken yet, which the tab's bar counts and offers to discard.
    public int WaitingChanges => _recovered?.Changes ?? 0;

    // Only the waiting changes go, without a question: the bar that offers this names them.
    public void DiscardWaiting()
    {
        if (_recovered is null)
        {
            return;
        }

        _recovered = null;
        _view.ShowRecovered(0, 0, _saveBlocked && _recoveredBlock);
        StateChanged?.Invoke(this, EventArgs.Empty);
    }

    // The edits name rows of the page shown, so a reload asks first while any is pending, as macOS asks.
    public async Task<bool> MayReloadAsync(ReloadReason reason)
    {
        // An open edit is a change too; one the grid cannot keep holds the reload back while it shows why.
        if (!_view.CommitOpenEdit())
        {
            return false;
        }

        if (!RowsHaveChanges)
        {
            return true;
        }

        if (!await _view.ConfirmDiscardForReloadAsync(reason).ConfigureAwait(true))
        {
            return false;
        }

        // The discarded edits took the blocked save with them, whether or not the reload then reads the page.
        Unblock();
        Edits?.Discard();
        return true;
    }

    public async Task RunAsync()
    {
        if (await MayReloadNowAsync(ReloadReason.Refresh).ConfigureAwait(true))
        {
            await LoadAsync(_page.Offset).ConfigureAwait(true);
        }
    }

    // The first time only, with nothing held yet to ask about; later shows keep what the tab read.
    public Task ShowAsync() => _shown ? Task.CompletedTask : LoadAsync(_page.Offset);

    // The exact count the estimate held back, or one that failed; a read that counts again takes its place.
    public async Task CountRowsAsync()
    {
        if (CanCountRows)
        {
            await _work.RunAsync(token => CountAsync(asked: true, token)).ConfigureAwait(true);
        }
    }

    // A refresh counts the table again and reads its columns again; its structure and filter choices go stale.
    public async Task RefreshAsync()
    {
        if (await MayReloadNowAsync(ReloadReason.Refresh).ConfigureAwait(true))
        {
            _page = _page with { Total = null, Estimate = null };
            _reopenTableEditor = true;
            // A key another client dropped or changed would lead to the wrong rows, so none is offered until read again.
            _keysVersion++;
            _keysStale = true;
            _keys?.Dispose();
            _keys = null;
            _structure.MarkStale();
            if (!_structureSaved)
            {
                _design?.MarkStale();
            }

            _choices.MarkStale();
            _info.MarkStale();
            await LoadAsync(_page.Offset, recount: true).ConfigureAwait(true);
        }
    }

    // Another table's drop can take a foreign key of this one with it: its keys, structure and filter choices are read
    // again, and the rows and their edits stay.
    public void ForgetCatalog()
    {
        _reopenTableEditor = true;
        _keysVersion++;
        _keysStale = true;
        _keys?.Dispose();
        _keys = null;
        _structure.MarkStale();
        _design?.MarkStale();
        _choices.MarkStale();
        if (!IsRunning && !IsSaving && _shown)
        {
            ReadKeysIfNeeded();
        }
    }

    // From the first page, counting the rows the filter picks; a filter the core refuses leaves the one shown.
    public async Task ApplyFilterAsync(TableFilter? filter)
    {
        if (!await MayReloadNowAsync(ReloadReason.Filter).ConfigureAwait(true))
        {
            return;
        }

        Filter = filter is { Rules.Count: 0 } && string.IsNullOrWhiteSpace(filter.RawSql) ? null : filter;
        await LoadAsync(0, recount: true).ConfigureAwait(true);
    }

    // A cell's rule joins the filter and the table reads again; false when it was already running, the user kept their
    // edits instead, or the filter was refused.
    public async Task<bool> FilterByAsync(FilterRule rule)
    {
        ArgumentNullException.ThrowIfNull(rule);
        var filter = CellFilters.With(Filter, rule);
        if (ReferenceEquals(filter, Filter))
        {
            return false;
        }

        await ApplyFilterAsync(filter).ConfigureAwait(true);
        return ReferenceEquals(Filter, filter);
    }

    // Read once per tab, and again after a refresh, since the table's columns can change.
    public Task<FilterChoices?> LoadFilterChoicesAsync() => _choices.LoadAsync(refresh: false);

    // Read beside the page, never in its way, and kept until a refresh of the tab or of the structure.
    public Task<TableStructure?> LoadStructureAsync(bool refresh) => _structure.LoadAsync(refresh);

    public Task<TableInfo?> LoadInfoAsync(bool refresh) => _info.LoadAsync(refresh);

    public async Task SortAsync(GridSort sort)
    {
        if (IsRunning || !await MayReloadNowAsync(ReloadReason.Sort).ConfigureAwait(true))
        {
            _results.Sort = _sort;
            return;
        }

        _sort = sort;
        _page = _page.At(0);
        await LoadAsync(_page.Offset).ConfigureAwait(true);
    }

    public Task FirstPageAsync() => PageToAsync(_ => 0, keepsResumes: true);

    public Task PreviousPageAsync() => PageToAsync(page => page.PreviousOffset, keepsResumes: true);

    public Task NextPageAsync() => PageToAsync(page => page.NextOffset, keepsResumes: true);

    public Task LastPageAsync() => _page.HasLast ? PageToAsync(page => page.LastOffset) : Task.CompletedTask;

    public async Task GoToPageAsync(long number)
    {
        if (_page.Accepts(number) && number != _page.Number)
        {
            await PageToAsync(page => page.OffsetOf(number)).ConfigureAwait(true);
        }
    }

    public Task ResizeAsync(int size) => ResizeToAsync(_page.Resized(size), size);

    public async Task ShowAllRowsAsync()
    {
        if (_page.Total is not { } total || !await _view.ConfirmAllRowsAsync(total).ConfigureAwait(true))
        {
            return;
        }

        var all = _page.AllRows();
        await ResizeToAsync(all, all.Size).ConfigureAwait(true);
    }

    // The results pane read the page: its rows, and the run's time and cut for the status.
    public void PageRead(long rows, long milliseconds, bool truncated)
    {
        Finished = new PageRun(milliseconds, truncated);
        _page = _page with { Rows = rows };
    }

    public bool IsDeleted(int row) => Edits?.IsDeleted(row) == true;

    // The text a cell's editor opens with: the pending edit, else the whole stored value, never the grid's cut text.
    public EditRefusal? StartEdit(int row, int column, out string text)
    {
        text = string.Empty;
        if (Refusal() is { } refused)
        {
            return refused;
        }

        return Rows(Edits!).StartEdit(row, column, out text);
    }

    // Each column of the row in the table's own order; a binary value shows as the grid shows it, 0x and hex. A stored
    // value past maxCharacters is cut and not edited here, so a large one is never read whole to show a row.
    public IReadOnlyList<RowField> FieldsAt(int row, int maxCharacters = CellValue.MaximumShownCharacters)
    {
        var columns = _results.Columns;
        var rows = ShownRows;
        var edits = Edits;
        if (row < 0 || (edits is null ? rows is null || row >= rows.RowCount : row >= edits.RowCount))
        {
            return [];
        }

        var fields = new List<RowField>(columns.Count);
        var count = edits is null ? columns.Count : Math.Min(columns.Count, edits.Columns.Count);
        for (var column = 0; column < count; column++)
        {
            var info = columns[column];
            var editable = CanEdit && edits is not null && CellRefusal(edits, row, column) is null;
            if (edits?.GetCell(row, column) is { } pending)
            {
                var edited = !edits.IsAdded(row);
                (string? Text, bool IsDefault) shown = pending switch
                {
                    CellEdit.Text typed => (typed.Value, false),
                    CellEdit.ServerDefault => (null, true),
                    _ => (null, false),
                };
                // A duplicated row's copy of a value is pending text: one with a NUL, or past maxCharacters, is shown
                // as the stored value would be, read only.
                var cut = shown.Text is { } whole && whole.Length > maxCharacters;
                var text = cut ? Head(shown.Text!, maxCharacters) : shown.Text;
                var canEdit = editable && !cut && text?.Contains('\0', StringComparison.Ordinal) != true;
                fields.Add(new RowField(
                    column, info.Name, info.TypeName, text, cut, shown.IsDefault, edited, canEdit));
                continue;
            }

            var held = StoredField(rows, row, column, info, maxCharacters);
            // An editable cell opens with its whole stored text, as the grid's editor does, once it fits.
            if (editable && !held.TextCut && Rows(edits!).ReadStored(row, column, out var stored) is null)
            {
                // A TextBox ends its text at a NUL, so such a value is shown and never edited here, as in the grid.
                var editableText = stored?.Contains('\0', StringComparison.Ordinal) != true;
                fields.Add(new RowField(column, info.Name, info.TypeName, stored, false, false, false, editableText));
                continue;
            }

            fields.Add(held);
        }

        return fields;
    }

    // Never between the halves of a surrogate pair.
    private static string Head(string text, int length) =>
        text[..(length > 0 && char.IsHighSurrogate(text[length - 1]) ? length - 1 : length)];

    private static RowField StoredField(ResultSet? rows, int row, int column, ResultColumn info, int maxCharacters)
    {
        if (rows is null || row >= rows.RowCount)
        {
            return new RowField(column, info.Name, info.TypeName, null, false, false, false, false);
        }

        try
        {
            if (rows.GetCellBytes(row, column, Math.Clamp(maxCharacters / 2, 1, CellValue.MaximumHexBytes)) is { } binary)
            {
                var hex = "0x" + Convert.ToHexStringLower(binary.Bytes.Span);
                var cut = binary.Bytes.Length < binary.Length;
                return new RowField(column, info.Name, info.TypeName, hex, cut, false, false, false);
            }

            return rows.GetCellTextHead(row, column, maxCharacters) is { } head
                ? new RowField(column, info.Name, info.TypeName, head.Text, head.Cut, false, false, false)
                : new RowField(column, info.Name, info.TypeName, null, false, false, false, false);
        }
        catch (TableProException)
        {
            return new RowField(column, info.Name, info.TypeName, null, false, false, false, false);
        }
    }

    // Read as the save will read it, so a cell the user leaves says why it would not save.
    public EditRefusal? CommitEdit(int row, int column, string text)
    {
        ArgumentNullException.ThrowIfNull(text);
        if (Refusal() is { } refused)
        {
            return refused;
        }

        return Rows(Edits!).CommitEdit(row, column, text);
    }

    public bool CanSetValue(int row, int column, CellValueKind kind) =>
        CanEdit && Edits is { } edits && EditedRows.CanSetValue(edits, row, column, kind);

    public EditRefusal? SetValue(int row, int column, CellValueKind kind)
    {
        if (Refusal() is { } refused)
        {
            return refused;
        }

        return Rows(Edits!).SetValue(row, column, kind);
    }

    // A new row holds the server's value where it has one, else NULL, until the user types.
    public EditRefusal? AddRow(out int row)
    {
        row = -1;
        if (Refusal() is { } refused)
        {
            return refused;
        }

        row = Edits!.AddRow();
        return null;
    }

    // Each copy starts its key and the columns the server computes as a new row would, as on macOS.
    public EditRefusal? DuplicateRows(IReadOnlyList<int> rows, out int last)
    {
        ArgumentNullException.ThrowIfNull(rows);
        last = -1;
        if (Refusal() is { } refused)
        {
            return refused;
        }

        last = Rows(Edits!).DuplicateRows(rows);
        return null;
    }

    // A new row goes at once; a data row is marked for the save to delete.
    public EditRefusal? DeleteRows(IReadOnlyList<int> rows)
    {
        ArgumentNullException.ThrowIfNull(rows);
        if (Refusal() is { } refused)
        {
            return refused;
        }

        Edits!.DeleteRows(rows);
        return null;
    }

    public EditRefusal? RestoreRows(IReadOnlyList<int> rows)
    {
        ArgumentNullException.ThrowIfNull(rows);
        if (Refusal() is { } refused)
        {
            return refused;
        }

        Edits!.RestoreRows(rows);
        return null;
    }

    public bool CanCopyAs(CopyAs format) => RowsClipboard.CanCopy(format, Edits, ShownRows, _session);

    // rows are grid rows and columns the set's in the order the grid shows them; the work runs off the UI thread.
    public PendingCopy? CopyAs(CopyAs format, IReadOnlyList<int> rows, IReadOnlyList<int> columns, int inClauseColumn) =>
        RowsClipboard.Copy(format, Edits, ShownRows, _session, rows, columns, inClauseColumn, () => (Edits, ShownRows));

    public Func<string?>? CopyCells(IReadOnlyList<int> rows, IReadOnlyList<int> columns, bool withHeaders) =>
        RowsClipboard.Cells(Edits, ShownRows, rows, columns, withHeaders);

    public bool CanPaste => CanEdit;

    public async Task<PasteOutcome> PasteAsync(
        Func<Task<(PasteSource? Source, PasteOutcome? Ended)>> clipboard, PasteTarget target)
    {
        if (Refusal() is { } refused)
        {
            return new PasteOutcome.Rejected(refused);
        }

        var edits = Edits!;
        return await RowsClipboard.PasteAsync(
                Rows(edits),
                clipboard,
                target,
                _view.ConfirmPasteAsync,
                () => ReferenceEquals(Edits, edits) && !_work.IsClosed,
                Refusal)
            .ConfigureAwait(true);
    }

    public async Task DiscardAsync()
    {
        // The open edit goes with the rest; kept or not, it is not saved.
        _view.CommitOpenEdit();
        if (!CanDiscard || !await _view.ConfirmDiscardAsync().ConfigureAwait(true) || Edits is not { } edits)
        {
            return;
        }

        _view.DiscardOpenEdit();
        Unblock();
        edits.Discard();
    }

    // The same plan a save makes, with the values it binds.
    public async Task PreviewAsync()
    {
        if (!_view.CommitOpenEdit() || !CanPreview || Edits is not { } edits)
        {
            return;
        }

        var (statements, failure) = Rows(edits).Preview();
        await _view.ShowPreviewAsync(statements, failure).ConfigureAwait(true);
    }

    // True once every change is written, or there was nothing to write.
    public Task<bool> SaveAsync() => Track(SaveEditsAsync(reload: true));

    // Pending changes are asked about first: Save closes only once it saved, Don't save closes, Cancel keeps the tab.
    public async Task<bool> ConfirmCloseAsync(bool offerSave)
    {
        // A save in flight is waited for, never asked about halfway; what it left pending is asked about after.
        await _save.ConfigureAwait(true);
        if (_design is { } design)
        {
            await design.SettleAsync().ConfigureAwait(true);
        }

        // An open edit the grid cannot keep holds the close back while it shows why.
        if (!_view.CommitOpenEdit())
        {
            return false;
        }

        if (!HasUnsavedChanges)
        {
            return true;
        }

        var answer = await _view.AskSaveBeforeCloseAsync(Title, offerSave).ConfigureAwait(true);
        return answer switch
        {
            SaveBeforeClose.Save when offerSave => await SaveAllAsync().ConfigureAwait(true),
            SaveBeforeClose.DontSave => true,
            _ => false,
        };
    }

    // The rows first, then the structure, each through its own gate; the close waits for both to land. Only the rows'
    // save is the tab's save in flight, which the structure's question about the rows waits for.
    private async Task<bool> SaveAllAsync()
    {
        var rowsSaved = false;
        if (RowsHaveChanges)
        {
            if (!await Track(SaveEditsAsync(reload: false)).ConfigureAwait(true))
            {
                return false;
            }

            rowsSaved = true;
        }

        if (_design is not { HasChanges: true } design || await design.SaveAsync().ConfigureAwait(true))
        {
            return true;
        }

        // The tab stays open, so the rows saved above are read again rather than shown as they were.
        if (rowsSaved)
        {
            await RefreshAsync().ConfigureAwait(true);
        }

        return false;
    }

    public void Stop() => _run?.Cancel();

    // From the view's first row with the shown filter and sort, whichever page shows, so "first N of M" holds.
    public async Task<TableShareRead> ReadForShareAsync(long maxRows, CancellationToken cancellationToken)
    {
        ArgumentOutOfRangeException.ThrowIfNegative(maxRows);
        var sort = _shownSort.Direction == SortDirection.None
            ? null
            : new ColumnSort(_shownSort.Column, _shownSort.Direction == SortDirection.Ascending);
        var filter = _shownFilter;
        var read = await _session.ReadTablePageAsync(Table, sort, filter, maxRows, 0, null, cancellationToken)
            .ConfigureAwait(true);
        try
        {
            QueryOutcome? outcome = null;
            await foreach (var queryEvent in read.Run.ReadEventsAsync(cancellationToken).ConfigureAwait(true))
            {
                if (queryEvent is QueryEvent.Finished finished)
                {
                    outcome = finished.Outcome;
                }
            }

            switch (outcome)
            {
                case QueryOutcome.Completed:
                    break;
                case QueryOutcome.Failed failed:
                    throw new TableProException(failed.Error);
                default:
                    throw new OperationCanceledException(cancellationToken);
            }

            var total = await _session.CountRowsAsync(Table, filter, cancellationToken).ConfigureAwait(true);
            return new TableShareRead(read.Run, read.VisibleColumns, read.ViewSql, total);
        }
        catch
        {
            read.Run.Dispose();
            throw;
        }
    }

    public Task CloseAsync() => _closing ??= CloseOnceAsync();

    private Task<bool> Track(Task<bool> save)
    {
        _save = save;
        return save;
    }

    // The page in flight, its count, a structure read and a save stop or end before what they use is let go.
    private async Task CloseOnceAsync()
    {
        _run?.Cancel();
        await _work.CloseAsync().ConfigureAwait(true);
        _run?.Dispose();
        _run = null;
        ForgetResumes();
        _results.Clear();
        SetEdits(null, null);
        _tableEditor?.Dispose();
        _tableEditor = null;
        _keys?.Dispose();
        _keys = null;
        _design?.Dispose();
        _design = null;
        await _session.ReleaseAsync().ConfigureAwait(true);
    }

    // Asked only when a reload can start, and checked again after the answer, which the user may take a while over.
    private async Task<bool> MayReloadNowAsync(ReloadReason reason) =>
        !IsRunning
        && !IsSaving
        && !_work.IsClosed
        && await MayReloadAsync(reason).ConfigureAwait(true)
        && !IsRunning
        && !IsSaving
        && !_work.IsClosed;

    private async Task PageToAsync(Func<TablePage, long> offset, bool keepsResumes = false)
    {
        if (await MayReloadNowAsync(ReloadReason.Page).ConfigureAwait(true))
        {
            await LoadAsync(offset(_page), keepsResumes: keepsResumes).ConfigureAwait(true);
        }
    }

    private async Task ResizeToAsync(TablePage page, int chosen)
    {
        if (IsRunning)
        {
            return;
        }

        var reloads = page.Size != _page.Size || page.Offset != _page.Offset;
        if (reloads && !await MayReloadNowAsync(ReloadReason.PageSize).ConfigureAwait(true))
        {
            return;
        }

        _chosenSize = chosen;
        if (reloads)
        {
            _page = page;
            await LoadAsync(_page.Offset).ConfigureAwait(true);
        }
    }

    // Recount after a filter, a refresh or a save, which can change the total; it is counted once the page is read.
    private async Task LoadAsync(long offset, bool recount = false, bool keepsResumes = false)
    {
        _shown = true;
        if (!IsRunning)
        {
            // Any read but a step between pages may change the rows, sort, filter or size a paging state was for.
            if (!keepsResumes)
            {
                ForgetResumes();
            }

            var loading = _work.RunAsync(token => LoadPageAsync(offset, recount, token));
            _loading = loading;
            await loading.ConfigureAwait(true);
        }
    }

    private async Task LoadPageAsync(long offset, bool recount, CancellationToken cancellationToken)
    {
        Finished = null;
        // Every reload asked first or saved, so nothing pending is lost here.
        SetEdits(null, null);
        SetRunning(true);
        try
        {
            await OpenTableEditorAsync(cancellationToken).ConfigureAwait(true);
            var page = _page.At(offset);
            // A default changed in Settings applies from the page holding the first row shown.
            if (_chosenSize is null && page.Size != PageSize)
            {
                page = page.Resized(PageSize);
                // A paging state resumes only a read of the size it was handed back for.
                ForgetResumes();
            }

            var sort = _sort.Direction == SortDirection.None
                ? null
                : new ColumnSort(_sort.Column, _sort.Direction == SortDirection.Ascending);
            var filter = Filter;
            var resume = _resumes.GetValueOrDefault(page.Offset);
            // The core binds the filter's values and stops the read at the page's size.
            var read = await _session.ReadTablePageAsync(
                    Table, sort, filter, page.Size, page.Offset, resume, cancellationToken)
                .ConfigureAwait(true);
            if (_work.IsClosed)
            {
                // The read started as the tab closed, so nothing else will stop it.
                read.Run.Cancel();
                read.Run.Dispose();
                return;
            }

            if (recount)
            {
                // A count of what was read before would land as this page's total.
                _counting?.Cancel();
                _counting = null;
                _countHeldBack = false;
            }

            _run?.Dispose();
            _run = read.Run;
            var shownPage = _page;
            _page = page with
            {
                CanSeek = read.CanSeek,
                Total = recount ? null : _page.Total,
                Estimate = recount ? null : _page.Estimate,
            };
            await _results.ShowRunAsync(_run, _sort, read.VisibleColumns, keptSets: 0, cancellationToken)
                .ConfigureAwait(true);
            if (_work.IsClosed)
            {
                return;
            }

            // A read that brought no page back (refused, timed out or stopped) leaves the tab on what last read.
            if (_results.Outcome is not QueryOutcome.Completed)
            {
                _sort = _shownSort;
                Filter = _shownFilter;
                _results.Sort = _shownSort;
                _page = shownPage with { Rows = _results.RowCount };
                BindEdits();
                _view.UpdatePager();
                return;
            }

            _shownSort = _sort;
            _shownFilter = filter;
            _filters?.Remember(Table, filter);
            var next = read.NextPage?.Invoke();
            KeepResume(page.NextOffset, next);
            _page = _page with
            {
                Rows = _results.RowCount,
                EndsTable = !read.CanSeek && next is null,
                CutForSize = _results.SizeLimit is not null,
            };
            // The server's rows are read again, so a save whose outcome was unknown may be judged by them now.
            Unblock();
            BindEdits();
            RestoreRecovered();
            CountIfNeeded();
            ReadKeysIfNeeded();
        }
        catch (TableProException exception)
        {
            if (!_work.IsClosed)
            {
                // A sort the engine cannot run or a filter the core cannot build; the rows shown keep theirs.
                _sort = _shownSort;
                Filter = _shownFilter;
                _results.Sort = _shownSort;
                _results.ShowError(exception.Error);
                BindEdits();
            }
        }
        finally
        {
            SetRunning(false);
        }
    }

    // The page at offset resumes here; once the server says nothing follows, that page is read by offset.
    private void KeepResume(long offset, IPageResume? resume)
    {
        if (_resumes.Remove(offset, out var kept) && !ReferenceEquals(kept, resume))
        {
            kept.Dispose();
        }

        if (resume is not null)
        {
            _resumes[offset] = resume;
        }
    }

    private void ForgetResumes()
    {
        foreach (var resume in _resumes.Values)
        {
            resume.Dispose();
        }

        _resumes.Clear();
    }

    // Once per tab, and again on a refresh, since the table's columns can change.
    private async Task OpenTableEditorAsync(CancellationToken cancellationToken)
    {
        if (_tableEditor is not null && !_reopenTableEditor)
        {
            return;
        }

        // A refresh reads the table's columns from the server, so a column another client changed is seen.
        var refresh = _reopenTableEditor;
        _reopenTableEditor = false;
        _tableEditor?.Dispose();
        _tableEditor = null;
        try
        {
            // One that opens as the tab closes stays in _tableEditor, which the close disposes.
            _tableEditor = await _session.OpenTableEditorAsync(Table, refresh, cancellationToken).ConfigureAwait(true);
        }
        catch (TableProException)
        {
            // The rows still show; without the catalog's columns the tab only reads them.
        }
    }

    // New edits for the set the page was read into, once a run read one, with what locks that page's rows.
    private void BindEdits()
    {
        if (_tableEditor is not { } editor || _results.ResultSetCount == 0)
        {
            SetEdits(null, null);
            return;
        }

        var shown = _results.ShownSet;
        try
        {
            _pageLock = editor.LockFor(shown);
        }
        catch (TableProException)
        {
            // Rows whose locks cannot be read are only read.
            SetEdits(null, null);
            return;
        }

        var rows = (int)Math.Clamp(_results.RowCount, 0, int.MaxValue);
        SetEdits(new TableEdits(editor, shown, rows), shown);
    }

    // Each change goes back as if typed on the row its key finds; a lock keeps every one, and the rest wait.
    private void RestoreRecovered()
    {
        if (_recovered is not { } recovered || Edits is not { } edits)
        {
            return;
        }

        if (Lock is not null)
        {
            _view.ShowRecovered(0, recovered.Changes, saveBlocked: false);
            return;
        }

        var rows = Rows(edits);
        var (restored, uncertain, waiting) = recovered.RestoreTo(edits, ReadStoredValues, (row, column, edit) =>
            CellRefusal(edits, row, column) is null && rows.Apply(row, column, edit) is null);
        _recovered = waiting;
        // Changes a save may have written wait for a reload or a discard before the next save, as here after one.
        if (uncertain)
        {
            _saveBlocked = true;
            _recoveredBlock = true;
        }

        _view.ShowRecovered(restored, waiting?.Changes ?? 0, uncertain);
        if (restored > 0)
        {
            OnEditsChanged(this, EventArgs.Empty);
        }
    }

    // A reload or a discard settles a save whose outcome was unknown, and a recovered notice that said so is told.
    private void Unblock()
    {
        _saveBlocked = false;
        if (_recoveredBlock)
        {
            _recoveredBlock = false;
            _view.ShowRecovered(0, WaitingChanges, saveBlocked: false);
        }
    }

    // A key column's stored values with their kinds, which name a row in the session file and find it again.
    private IReadOnlyList<StoredValue> ReadStoredValues(int column, int firstRow, int rowCount) =>
        _tableEditor!.GetStoredValues(_editsRows, column, firstRow, rowCount);

    private void SetEdits(TableEdits? edits, ResultSet? rows)
    {
        if (Edits is null && edits is null)
        {
            _editsRows = null;
            return;
        }

        if (Edits is { } old)
        {
            old.Changed -= OnEditsChanged;
        }

        Edits = edits;
        _editsRows = rows;
        if (edits is not null)
        {
            edits.Changed += OnEditsChanged;
        }

        OnEditsChanged(this, EventArgs.Empty);
    }

    private void OnEditsChanged(object? sender, EventArgs e)
    {
        _view.ShowEdits();
        StateChanged?.Invoke(this, EventArgs.Empty);
    }

    // The edits name rows of one set; once the grid shows another, as when the tab lets go of its rows, they go.
    private void OnShownSetChanged(object? sender, EventArgs e)
    {
        if (Edits is not null && !ReferenceEquals(_results.ShownSet, _editsRows))
        {
            SetEdits(null, null);
        }

        ShownRowsChanged?.Invoke(this, EventArgs.Empty);
    }

    private EditRefusal? Refusal()
    {
        if (!AcceptsEdits)
        {
            return EditRefusal.Busy.Instance;
        }

        return Lock is { } locked ? new EditRefusal.TableLocked(locked) : null;
    }

    private static EditRefusal? CellRefusal(TableEdits edits, int row, int column) =>
        EditedRows.CellRefusal(edits, row, column);

    // The page's edits over the set they were made on, read and checked by the table's editor.
    private EditedRows Rows(TableEdits edits) => new(_tableEditor!, edits, _editsRows);

    private async Task<bool> SaveEditsAsync(bool reload)
    {
        if (!_view.CommitOpenEdit())
        {
            return false;
        }

        if (_saveBlocked || Lock is not null)
        {
            _view.ShowEditRefusal(_saveBlocked ? EditRefusal.SaveBlocked.Instance : Refusal()!);
            return false;
        }

        if (!CanSave || Edits is not { } edits)
        {
            return false;
        }

        return await RunSaveAsync(edits, reload).ConfigureAwait(true);
    }

    // The delete question comes at every Safe Mode level, as on macOS, then the level's own.
    private async Task<bool> RunSaveAsync(TableEdits edits, bool reload)
    {
        SavePreview preview;
        try
        {
            preview = edits.Preview();
        }
        catch (TableProException exception)
        {
            await _view.ShowSaveFailedAsync(exception.Error, incomplete: false).ConfigureAwait(true);
            return false;
        }

        if (preview.IsEmpty)
        {
            edits.Discard();
            return true;
        }

        if (preview.Gate == SaveGate.Refuse)
        {
            _view.ShowEditRefusal(new EditRefusal.TableLocked(EditLock.ReadOnlyConnection));
            return false;
        }

        var deletes = checked((int)preview.Deletes);
        if (deletes > 0 && !await _view.ConfirmDeleteAsync(Table.Name, deletes).ConfigureAwait(true))
        {
            return false;
        }

        var confirmed = preview.Gate == SaveGate.Run;
        if (preview.Gate == SaveGate.Confirm)
        {
            if (!await _view.ConfirmSaveAsync(_session.Name, preview.Statements).ConfigureAwait(true))
            {
                _view.ShowSaveCancelled();
                return false;
            }

            confirmed = true;
        }

        // Asked while the tab closed or its rows went, the save no longer names what it was planned for.
        if (!ReferenceEquals(edits, Edits) || !CanSave)
        {
            return false;
        }

        RowSaveOutcome? outcome = null;
        CoreError? failure = null;
        // A save is not stopped halfway: a close waits for the server's answer and for what the answer changes here.
        await _work.RunAsync(async _ =>
        {
            SetSaving(true);
            try
            {
                // On disk before the first statement: an end while it runs leaves the edits blocked, not saved twice.
                _view.WriteSessionNow();
                (outcome, failure) = await Rows(edits).SaveAsync(confirmed).ConfigureAwait(true);
            }
            finally
            {
                SetSaving(false);
            }

            // The editor settles the tracker: a commit drops the saved rows, an unknown outcome refuses the next save.
            if (outcome is RowSaveOutcome.Unknown)
            {
                _saveBlocked = true;
                OnEditsChanged(this, EventArgs.Empty);
            }
        }).ConfigureAwait(true);

        // A tab that closed meanwhile says nothing more.
        if (_work.IsClosed)
        {
            return outcome is RowSaveOutcome.Saved;
        }

        return await AfterSaveAsync(outcome, failure, reload).ConfigureAwait(true);
    }

    private async Task<bool> AfterSaveAsync(RowSaveOutcome? outcome, CoreError? failure, bool reload)
    {
        switch (outcome)
        {
            case RowSaveOutcome.Saved:
                if (reload)
                {
                    // Rows came and went, so the page is read again and the table counted again, without asking.
                    _page = _page with { Total = null, Estimate = null };
                    await LoadAsync(_page.Offset, recount: true).ConfigureAwait(true);
                }

                return true;
            case RowSaveOutcome.RolledBack rolledBack:
                await _view.ShowSaveFailedAsync(rolledBack.Error, incomplete: false).ConfigureAwait(true);
                FocusRow(rolledBack.Row);
                return false;
            case RowSaveOutcome.Unknown unknown:
                await _view.ShowSaveFailedAsync(unknown.Error, incomplete: true).ConfigureAwait(true);
                FocusRow(unknown.Row);
                return false;
            default:
                if (failure is not null)
                {
                    await _view.ShowSaveFailedAsync(failure, incomplete: false).ConfigureAwait(true);
                }

                return false;
        }
    }

    // The row of the change the engine said the save stopped at.
    private void FocusRow(long? row)
    {
        if (EditedRows.RowOf(row) is { } at)
        {
            _view.FocusRow(at);
        }
    }

    private void SetSaving(bool saving)
    {
        IsSaving = saving;
        _view.ShowSaving(saving);
        _view.ShowEdits();
        StateChanged?.Invoke(this, EventArgs.Empty);
    }

    private bool IsChanged(TableEdits edits, int row, string name)
    {
        for (var column = 0; column < _results.Columns.Count && column < edits.Columns.Count; column++)
        {
            if (string.Equals(_results.Columns[column].Name, name, StringComparison.Ordinal))
            {
                return edits.GetCell(row, column) is not null;
            }
        }

        return false;
    }

    private async void ReadKeysIfNeeded()
    {
        if (!_keysStale || _readingKeys || _work.IsClosed)
        {
            return;
        }

        _keysStale = false;
        _readingKeys = true;
        var version = _keysVersion;
        try
        {
            await _work.RunAsync(async token =>
            {
                ITableKeys keys;
                try
                {
                    keys = await _session.ReadTableKeysAsync(Table, token).ConfigureAwait(true);
                }
                catch (Exception exception) when (exception is TableProException or OperationCanceledException)
                {
                    // An engine without foreign keys, a read that failed or one the server stopped; a refresh reads
                    // them again.
                    return;
                }

                // Read before a refresh or as the tab closed, the keys may no longer be the table's.
                if (_work.IsClosed || version != _keysVersion)
                {
                    keys.Dispose();
                    return;
                }

                _keys?.Dispose();
                _keys = keys;
            }).ConfigureAwait(true);
        }
        finally
        {
            _readingKeys = false;
        }

        // A refresh while this read ran wants its own, which its page could not start while this one ran.
        if (version != _keysVersion && !IsRunning)
        {
            ReadKeysIfNeeded();
        }
    }

    private async void CountIfNeeded() =>
        await _work.RunAsync(token => CountAsync(asked: false, token)).ConfigureAwait(true);

    // A first page that is not full holds the whole table; otherwise the estimate decides, then the server counts.
    private async Task CountAsync(bool asked, CancellationToken closing)
    {
        // A page turn, sort or resize leaves a count the user asked for to finish.
        if (!asked && (_page.Total is not null || !_page.CanSeek || _countHeldBack || (_counting is not null && _countAsked)))
        {
            _view.UpdatePager();
            return;
        }

        if (!asked && _page.Offset == 0 && _page.Rows < _page.Size)
        {
            _page = _page with { Total = _page.Rows };
            _view.UpdatePager();
            return;
        }

        _counting?.Cancel();
        using var counting = CancellationTokenSource.CreateLinkedTokenSource(closing);
        _counting = counting;
        _countAsked = asked;
        _view.UpdatePager();
        var filter = _shownFilter;
        try
        {
            if (!asked)
            {
                if (!await CountsAfterEstimateAsync(filter, counting).ConfigureAwait(true))
                {
                    return;
                }

                _view.UpdatePager();
            }

            var total = await _session.CountRowsAsync(Table, filter, counting.Token).ConfigureAwait(true);
            if (Owns(counting))
            {
                _page = _page with { Total = total };
            }
        }
        catch (Exception exception) when (exception is TableProException or OperationCanceledException)
        {
            // Without a count the pager still pages forward while pages come back full.
        }
        finally
        {
            if (ReferenceEquals(_counting, counting))
            {
                _counting = null;
                if (!_work.IsClosed)
                {
                    _view.UpdatePager();
                }
            }
        }
    }

    // As macOS decides; under a filter the whole table's estimate is no total, so it only decides whether to count.
    private async Task<bool> CountsAfterEstimateAsync(TableFilter? filter, CancellationTokenSource counting)
    {
        RowEstimate? estimate;
        try
        {
            estimate = await _session.EstimateRowsAsync(Table, counting.Token).ConfigureAwait(true);
        }
        catch (TableProException)
        {
            // Without an estimate the server counts, as it did before there was one.
            estimate = null;
        }

        if (!Owns(counting))
        {
            return false;
        }

        if (estimate is { } known && filter is null)
        {
            if (known.IsExact)
            {
                _page = _page with { Total = known.Rows };
                return false;
            }

            _page = _page with { Estimate = known.Rows };
        }

        if (estimate is { } held && held.Rows >= _settings().CountRowsIfEstimateLessThan)
        {
            _countHeldBack = true;
            return false;
        }

        return true;
    }

    // A count or estimate that lands as the tab closes, or once a read that counts again took its place, is not shown.
    private bool Owns(CancellationTokenSource counting) => !_work.IsClosed && ReferenceEquals(_counting, counting);

    private void SetRunning(bool running)
    {
        IsRunning = running;
        _view.ShowRunning(running);
        StateChanged?.Invoke(this, EventArgs.Empty);
    }
}

// A read a tab keeps until a refresh makes it stale. Asked for again while it runs, it is waited for, not run twice.
internal sealed class KeptRead<T>(TabWork work, Func<CancellationToken, Task<T>> read, Action<CoreError> failed)
    where T : class
{
    private int _version;
    private int _keptVersion = -1;
    private Task<T?>? _reading;
    private int _readingVersion;

    public T? Value { get; private set; }

    public void MarkStale() => _version++;

    public async Task<T?> LoadAsync(bool refresh)
    {
        if (refresh)
        {
            _version++;
        }

        if (Value is { } kept && _keptVersion == _version)
        {
            return kept;
        }

        // A read that started before the refresh runs on, but only a newer one replaces what it keeps.
        if (_reading is null || _readingVersion != _version)
        {
            _readingVersion = _version;
            _reading = ReadAsync(_version);
        }

        var reading = _reading;
        try
        {
            return await reading.ConfigureAwait(true);
        }
        finally
        {
            if (ReferenceEquals(_reading, reading))
            {
                _reading = null;
            }
        }
    }

    // In the tab's work, so a close stops it and waits for it before the session is let go.
    private async Task<T?> ReadAsync(int version)
    {
        T? value = null;
        await work.RunAsync(async token =>
        {
            try
            {
                value = await read(token).ConfigureAwait(true);
            }
            catch (TableProException exception)
            {
                if (!work.IsClosed)
                {
                    failed(exception.Error);
                }

                return;
            }

            if (!work.IsClosed && version > _keptVersion)
            {
                Value = value;
                _keptVersion = version;
            }
        }).ConfigureAwait(true);
        return work.IsClosed ? null : value;
    }
}

// What a grid menu offers from one row, and the page and keys it was worked out from, so a choice made later
// follows that row or nothing.
public sealed record ReferenceMenu(RowReferences References, ITableKeys? Keys, ResultSet? Rows, int Row)
{
    public static ReferenceMenu None { get; } = new(RowReferences.None, null, null, -1);
}
