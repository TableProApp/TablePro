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

    // A row holding a value no copy names exactly, as text that may not name it or one the driver could not decode.
    public sealed record NotCopyable : EditRefusal
    {
        public static NotCopyable Instance { get; } = new();
    }
}

// What the host view reports for Table Auto Refresh without coupling the model to WinUI.
public readonly record struct AutoRefreshHostState
{
    public AutoRefreshHostState()
    {
    }

    public bool WindowIsVisible { get; init; } = true;

    public bool IsSelectedInWindow { get; init; } = true;

    public bool IsConnected { get; init; } = true;

    public bool IsDataView { get; init; } = true;

    public bool HoldsTransaction { get; init; }

    public bool HasSidebarDataWork { get; init; }

    public bool GridHoldsTransientUi { get; init; }

    public bool GridIsTrackingInteraction { get; init; }

    public bool InspectorHoldsValueWindow { get; init; }

    public bool ShowsSafeModePrompt { get; init; }

    public bool HasSelection { get; init; }

    public IReadOnlyList<int> SelectedRows { get; init; } = [];
}

// What a table tab shows and asks; the view words the pager from the tab's Page.
public interface ITableTabView : IRowEditView
{
    void ShowRunning(bool running);

    void UpdatePager();

    // Auto-refresh host signals; defaults allow existing fakes that do not test auto-refresh to stay minimal.
    AutoRefreshHostState AutoRefreshHost => new();

    // Asked first, as macOS asks: a large table on one page takes a lot of memory.
    Task<bool> ConfirmAllRowsAsync(long total);

    // The open editor's text where it differs from what it opened with; null otherwise.
    CellDraft? OpenDraft { get; }

    // Writes the session file at once, the edits marked uncertain; a write the file refuses is logged, never thrown.
    void WriteSessionNow();

    // A confirmed Discard drops what is still typed and not kept, a refused value included.
    void DiscardOpenEdit();

    // Pending edits would go with the page's rows. Without Save when offerSave is off, as after an unsure save.
    Task<SaveBeforeClose> AskSaveBeforeReloadAsync(ReloadReason reason, string table, bool offerSave);

    // A structure change reads the rows again, so the rows' pending edits are saved or dropped before it runs.
    Task<SaveBeforeClose> AskSaveRowsBeforeStructureAsync(string tab);

    // The filter followed a structure change: a renamed column's rules took its new name and a dropped one's went.
    void ShowFilterFollowed();

    // The rows and their edits stay as they are.
    void ShowStructureFailed(CoreError failure);

    // Without the columns and their operators the filter bar has nothing to offer.
    void ShowFilterChoicesFailed(CoreError failure);

    // The page could not be read, which the results pane says; readAgain asks for that page, sort and filter once more.
    void OfferReadAgain(Func<Task> readAgain);

    // The details pane's table figures could not be read; the rows stay as they are.
    void ShowTableInfoFailed(CoreError failure);

    // Recovered changes back and waiting, and whether Save waits for a reload or a discard; all empty hides it.
    void ShowRecovered(int restored, int waiting, bool saveBlocked);
}

// A sort and a filter are the page's ORDER BY and WHERE, so they order and pick from the whole table.
public sealed class TableTab : IWorkspaceTab, IRowsClipboard, IRowEditHost
{
    private readonly ITabSession _session;
    private readonly ITableTabView _view;
    private readonly IResultsView _results;
    private readonly Func<AppSettings> _settings;
    private readonly TabWork _work = new();
    private readonly RowEditing _rowEditing;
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

    // True once at least one page read completed successfully; auto-refresh waits before that.
    private bool _hasLoaded;

    // Set while an auto-refresh tick reads in place, keeping state and toolbar quiet.
    private bool _quietLoading;

    // The set the edits name rows of, which the core reads each key and stored value from.
    private ResultSet? _editsRows;

    // Read once a page shows and again after a refresh; a read that fails leaves the grid's menu without references.
    private ITableKeys? _keys;
    private bool _keysStale = true;
    private bool _readingKeys;
    private int _keysVersion;
    private EditLock? _pageLock;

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
        _rowEditing = new RowEditing(this, _work);
        Table = table;
        ObjectKind = kind;
        _chosenSize = restore?.PageSize is { } size ? Math.Clamp(size, 1, TablePage.LargestSize) : null;
        // Read once: a later change of the setting is for new tabs, not this one.
        WrapsText = restore?.WrapText ?? settings().GridWrapText;
        var first = TablePage.First(PageSize);
        _sort = restore?.Sort ?? GridSort.None;
        // A page cut short leaves the next one between two sizes, where a copy of the tab starts too.
        var offset = restore?.Offset ?? 0;
        _page = first.At(restore?.Sort is null ? offset / first.Size * first.Size : offset);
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

    // The order of the rows shown.
    public GridSort ShownSort => _shownSort;

    public event EventHandler? StateChanged;

    // The grid shows another set: a page arrived, or the tab let go of its rows.
    public event EventHandler? ShownRowsChanged;

    // Fired only when the session-only interval or visible pause note changes; ticks never raise StateChanged.
    public event EventHandler? AutoRefreshChanged;

    // Fired when a manual refresh settles so the view timer restarts for a full interval.
    public event EventHandler? AutoRefreshResetRequested;

    public TableAutoRefreshInterval AutoRefreshInterval { get; private set; } = TableAutoRefreshInterval.Off;

    public TableAutoRefreshPause? AutoRefreshPause { get; private set; }

    public TableName Table { get; }

    // What the structure is read as: a table, a view or another object with rows.
    public ObjectKind ObjectKind { get; }

    public string Title => Table.Name;

    public TabKind Kind => TabKind.Table;

    public bool IsRunning { get; private set; }

    public bool IsSaving => _rowEditing.IsSaving;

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
        await _rowEditing.LastSave.ConfigureAwait(true);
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
                return await _rowEditing.SaveAsync(ReadAfterSaveAsync).ConfigureAwait(true);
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

    public bool CanSave => _rowEditing.CanSave;

    public bool CanDiscard => RowsHaveChanges && !IsRunning && !IsSaving && !StructureBusy;

    public bool CanPreview => RowsHaveChanges && _tableEditor is not null && !IsSaving && !StructureBusy;

    public bool CanUndoEdit => _rowEditing.CanUndo;

    public bool CanRedoEdit => _rowEditing.CanRedo;

    public void UndoEdit() => _rowEditing.Undo();

    public void RedoEdit() => _rowEditing.Redo();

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
        var pending = SavedEdits.From(edits, ReadStoredValues, uncertain: _rowEditing.SaveBlocked || IsSaving, draft);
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
        _view.ShowRecovered(0, 0, _rowEditing.SaveBlocked && _recoveredBlock);
        StateChanged?.Invoke(this, EventArgs.Empty);
    }

    // The edits name rows of the page shown, so a reload asks first while any is pending: Save goes on only once every
    // change is written, Don't save drops them, and Cancel keeps them and the page.
    public async Task<bool> MayReloadAsync(ReloadReason reason)
    {
        // An open edit is a change too; one the grid cannot keep holds the reload back while it shows why.
        if (!_view.CommitOpenEdit())
        {
            return false;
        }

        // Asked again while any is left, as when the read after a save puts recovered changes back on the page.
        while (RowsHaveChanges)
        {
            switch (await _view.AskSaveBeforeReloadAsync(reason, Title, CanSave).ConfigureAwait(true))
            {
                // Read again at once, since a filter or a sort the server refuses leaves this page shown.
                case SaveBeforeClose.Save:
                    if (!await SaveAsync().ConfigureAwait(true))
                    {
                        return false;
                    }

                    break;
                case SaveBeforeClose.DontSave:
                    // The dropped edits took the blocked save with them, whether or not the reload then reads the page.
                    Unblock();
                    Edits?.Discard();
                    return true;
                default:
                    return false;
            }
        }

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
            AutoRefreshResetRequested?.Invoke(this, EventArgs.Empty);
        }
    }

    public void SetAutoRefreshInterval(TableAutoRefreshInterval interval)
    {
        if (Kind != TabKind.Table || _work.IsClosed)
        {
            return;
        }

        if (AutoRefreshInterval == interval && AutoRefreshPause is null)
        {
            return;
        }

        AutoRefreshInterval = interval;
        AutoRefreshPause = null;
        AutoRefreshChanged?.Invoke(this, EventArgs.Empty);
    }

    public TableAutoRefreshGate BuildAutoRefreshGate(bool previousTickFailed = false)
    {
        var host = _view.AutoRefreshHost;
        var hasPrimaryKey = _tableEditor is { } editor && editor.Columns.Any(column => column.PrimaryKey);
        return new TableAutoRefreshGate
        {
            IsTableTab = Kind == TabKind.Table && !_work.IsClosed,
            PreviousTickFailed = previousTickFailed,
            HasLoaded = _hasLoaded,
            WindowIsVisible = host.WindowIsVisible,
            IsSelectedInWindow = host.IsSelectedInWindow,
            IsConnected = host.IsConnected,
            IsDataView = host.IsDataView,
            HoldsTransaction = host.HoldsTransaction,
            HoldsUnsavedWork = HasUnsavedChanges,
            HasSidebarDataWork = host.HasSidebarDataWork,
            IsEditingCell = _view.HasOpenEdit,
            GridHoldsTransientUi = host.GridHoldsTransientUi,
            GridIsTrackingInteraction = host.GridIsTrackingInteraction,
            InspectorHoldsValueWindow = host.InspectorHoldsValueWindow,
            IsLoading = IsRunning || IsSaving,
            IsCountPending = IsCounting,
            IsLoadingMore = false,
            ShowsSafeModePrompt = host.ShowsSafeModePrompt,
            HasSelection = host.HasSelection,
            HasPrimaryKey = hasPrimaryKey,
        };
    }

    // Runs one silent keep-place tick. Returns true to keep the schedule running, false to stop it.
    public async Task<bool> AutoRefreshTickAsync()
    {
        if (!TableAutoRefresh.IsOn(AutoRefreshInterval) || _work.IsClosed)
        {
            EndAutoRefresh();
            return false;
        }

        var decision = TableAutoRefresh.Evaluate(BuildAutoRefreshGate());
        switch (decision)
        {
            case TableAutoRefreshDecision.Stopped:
                EndAutoRefresh();
                return false;
            case TableAutoRefreshDecision.Wait wait:
                RecordAutoRefreshPause(TableAutoRefresh.HasNote(wait.Pause) ? wait.Pause : null);
                return true;
            case TableAutoRefreshDecision.Refresh:
                RecordAutoRefreshPause(null);
                break;
            default:
                return false;
        }

        var failed = false;
        await _work.RunAsync(async token =>
        {
            failed = await LoadPageQuietlyAsync(token).ConfigureAwait(true);
        }).ConfigureAwait(true);

        var settled = TableAutoRefresh.Evaluate(BuildAutoRefreshGate(previousTickFailed: failed));
        if (settled is TableAutoRefreshDecision.Stopped)
        {
            EndAutoRefresh();
            return false;
        }

        return true;
    }

    private void EndAutoRefresh()
    {
        if (AutoRefreshInterval == TableAutoRefreshInterval.Off && AutoRefreshPause is null)
        {
            return;
        }

        AutoRefreshInterval = TableAutoRefreshInterval.Off;
        AutoRefreshPause = null;
        AutoRefreshChanged?.Invoke(this, EventArgs.Empty);
    }

    private void RecordAutoRefreshPause(TableAutoRefreshPause? pause)
    {
        if (AutoRefreshPause == pause)
        {
            return;
        }

        AutoRefreshPause = pause;
        AutoRefreshChanged?.Invoke(this, EventArgs.Empty);
    }

    private bool AutoRefreshHeldMidRead()
    {
        if (_work.IsClosed || _view.HasOpenEdit)
        {
            return true;
        }

        var host = _view.AutoRefreshHost;
        return host.GridHoldsTransientUi || host.InspectorHoldsValueWindow;
    }

    // Quiet read for auto-refresh: keeps Total/Estimate, skips recount, keeps structure/design/choices/info,
    // keeps _tableEditor, does not commit open edits, does not fire StateChanged, and drops rows if UI became busy.
    private async Task<bool> LoadPageQuietlyAsync(CancellationToken cancellationToken)
    {
        if (IsRunning || IsSaving || _work.IsClosed)
        {
            return false;
        }

        var capturedKeys = CaptureSelectedRowKeys(_view.AutoRefreshHost.SelectedRows);
        var (askedSort, askedFilter) = (_shownSort, _shownFilter);
        var page = _page;
        var failed = false;
        IsRunning = true;
        _quietLoading = true;
        try
        {
            var sort = askedSort.Direction == SortDirection.None
                ? null
                : new ColumnSort(askedSort.Column, askedSort.Direction == SortDirection.Ascending);
            var resume = _resumes.GetValueOrDefault(page.Offset);
            var read = await _session.ReadTablePageAsync(
                    Table, sort, askedFilter, page.Size, page.Offset, resume, cancellationToken)
                .ConfigureAwait(true);
            var adoptedRun = false;
            var newRun = read.Run;
            try
            {
                if (_work.IsClosed || AutoRefreshHeldMidRead())
                {
                    return false;
                }

                var options = new QuietRunOptions(
                    ShouldApply: () => !AutoRefreshHeldMidRead(),
                    SelectRows: capturedKeys is null ? null : rows => MatchSelection(rows, capturedKeys));
                var applied = await _results.ShowQuietRunAsync(
                        newRun, askedSort, read.VisibleColumns, options, cancellationToken)
                    .ConfigureAwait(true);
                if (!applied || _work.IsClosed)
                {
                    return false;
                }

                var previousRun = _run;
                _run = newRun;
                adoptedRun = true;
                previousRun?.Dispose();
            }
            finally
            {
                if (!adoptedRun)
                {
                    newRun.Cancel();
                    newRun.Dispose();
                }
            }

            if (_results.Outcome is QueryOutcome.Failed or QueryOutcome.TimedOut)
            {
                OfferReadAgain(askedSort, askedFilter, page.Offset, recount: false);
                failed = true;
                return true;
            }

            if (_results.Outcome is not QueryOutcome.Completed)
            {
                return false;
            }

            var next = read.NextPage?.Invoke();
            KeepResume(page.NextOffset, next);
            _page = _page with
            {
                Rows = _results.RowCount,
                EndsTable = !read.CanSeek && next is null,
                CutForSize = _results.SizeLimit is not null,
            };
            _hasLoaded = true;
            Unblock();
            BindEditsQuietly();
            RestoreRecovered();
            _view.UpdatePager();
            return false;
        }
        catch (TableProException exception)
        {
            if (!_work.IsClosed)
            {
                _results.ShowError(exception.Error);
                OfferReadAgain(askedSort, askedFilter, page.Offset, recount: false);
                failed = true;
            }

            return failed;
        }
        finally
        {
            IsRunning = false;
            _quietLoading = false;
        }
    }

    private IReadOnlyList<IReadOnlyList<StoredValue>>? CaptureSelectedRowKeys(IReadOnlyList<int> selectedRows)
    {
        if (selectedRows.Count == 0 || _tableEditor is not { } editor || _editsRows is not { } rows)
        {
            return null;
        }

        return CaptureRowKeys(editor, rows, selectedRows);
    }

    private TableRefreshSelection MatchSelection(ResultSet? nextRows, IReadOnlyList<IReadOnlyList<StoredValue>> keys)
    {
        if (_tableEditor is not { } editor || nextRows is null)
        {
            return TableRefreshSelection.Clear;
        }

        var matched = MatchRowKeys(editor, nextRows, keys);
        if (matched.Count == 0)
        {
            return TableRefreshSelection.Clear;
        }

        return new TableRefreshSelection(matched[0], matched[^1], Reset: false);
    }

    internal static IReadOnlyList<IReadOnlyList<StoredValue>>? CaptureRowKeys(
        ITableEditor editor, ResultSet? rows, IReadOnlyList<int> selectedRows)
    {
        var keyColumns = KeyColumnIndices(editor.Columns);
        if (keyColumns.Count == 0 || selectedRows.Count == 0)
        {
            return null;
        }

        var validRows = new List<int>(selectedRows.Count);
        var minRow = int.MaxValue;
        var maxRow = int.MinValue;
        foreach (var row in selectedRows)
        {
            if (row < 0)
            {
                continue;
            }

            validRows.Add(row);
            if (row < minRow)
            {
                minRow = row;
            }

            if (row > maxRow)
            {
                maxRow = row;
            }
        }

        if (validRows.Count == 0)
        {
            return null;
        }

        // Batch one read per key column instead of one FFI call per selected cell.
        var span = maxRow - minRow + 1;
        if (span <= 0)
        {
            return null;
        }

        var columns = new IReadOnlyList<StoredValue>[keyColumns.Count];
        try
        {
            for (var i = 0; i < keyColumns.Count; i++)
            {
                var values = editor.GetStoredValues(rows, keyColumns[i], minRow, span);
                if (values.Count < span)
                {
                    return null;
                }

                columns[i] = values;
            }
        }
        catch (TableProException)
        {
            return null;
        }

        var captured = new List<IReadOnlyList<StoredValue>>(validRows.Count);
        foreach (var row in validRows)
        {
            var offset = row - minRow;
            var parts = new StoredValue[keyColumns.Count];
            for (var i = 0; i < keyColumns.Count; i++)
            {
                parts[i] = columns[i][offset];
            }

            captured.Add(parts);
        }

        return captured;
    }

    internal static IReadOnlyList<int> MatchRowKeys(
        ITableEditor editor, ResultSet? rows, IReadOnlyList<IReadOnlyList<StoredValue>> capturedKeys) =>
        rows is null
            ? []
            : MatchRowKeys(editor, rows, rows.RowCount, capturedKeys);

    internal static IReadOnlyList<int> MatchRowKeys(
        ITableEditor editor, ResultSet? rows, long totalRows, IReadOnlyList<IReadOnlyList<StoredValue>> capturedKeys)
    {
        var keyColumns = KeyColumnIndices(editor.Columns);
        if (keyColumns.Count == 0 || capturedKeys.Count == 0)
        {
            return [];
        }

        var rowCount = (int)Math.Clamp(totalRows, 0, int.MaxValue);
        if (rowCount == 0)
        {
            return [];
        }

        var targets = new HashSet<RowKey>(capturedKeys.Select(parts => new RowKey(parts)));
        var columnValues = new IReadOnlyList<StoredValue>[keyColumns.Count];
        try
        {
            for (var i = 0; i < keyColumns.Count; i++)
            {
                columnValues[i] = editor.GetStoredValues(rows, keyColumns[i], 0, rowCount);
            }
        }
        catch (TableProException)
        {
            return [];
        }

        var matched = new List<int>();
        for (var row = 0; row < rowCount; row++)
        {
            var parts = new StoredValue[keyColumns.Count];
            var complete = true;
            for (var i = 0; i < keyColumns.Count; i++)
            {
                if (row >= columnValues[i].Count)
                {
                    complete = false;
                    break;
                }

                parts[i] = columnValues[i][row];
            }

            if (complete && targets.Contains(new RowKey(parts)))
            {
                matched.Add(row);
            }
        }

        return matched;
    }

    private static List<int> KeyColumnIndices(IReadOnlyList<EditColumn> columns) =>
        [.. Enumerable.Range(0, columns.Count).Where(column => columns[column].PrimaryKey)];

    private sealed class RowKey(IReadOnlyList<StoredValue> parts) : IEquatable<RowKey>
    {
        private readonly IReadOnlyList<StoredValue> _parts = parts;

        public bool Equals(RowKey? other)
        {
            if (other is null || _parts.Count != other._parts.Count)
            {
                return false;
            }

            for (var i = 0; i < _parts.Count; i++)
            {
                if (!EqualityComparer<StoredValue>.Default.Equals(_parts[i], other._parts[i]))
                {
                    return false;
                }
            }

            return true;
        }

        public override bool Equals(object? obj) => obj is RowKey other && Equals(other);

        public override int GetHashCode()
        {
            var hash = new HashCode();
            foreach (var part in _parts)
            {
                hash.Add(part);
            }

            return hash.ToHashCode();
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
        await LoadAsync(0).ConfigureAwait(true);
    }

    public Task FirstPageAsync() => PageToAsync(_ => 0, keepsResumes: true);

    public Task PreviousPageAsync() => PageToAsync(page => page.PreviousOffset, keepsResumes: true);

    // Rows a save deleted on the way can leave no page after this one.
    public Task NextPageAsync() =>
        PageToAsync(page => page.HasNext ? page.NextOffset : page.Offset, keepsResumes: true);

    public Task LastPageAsync() =>
        _page.HasLast ? PageToAsync(page => page.LastOffset, needsTotal: true) : Task.CompletedTask;

    public async Task GoToPageAsync(long number)
    {
        if (_page.Accepts(number) && number != _page.Number)
        {
            // Rows a save deleted on the way can take the page picked with them.
            await PageToAsync(page => Math.Min(page.OffsetOf(number), page.LastOffset), needsTotal: true)
                .ConfigureAwait(true);
        }
    }

    public Task ResizeAsync(int size) => ResizeToAsync(page => page.Resized(size), size);

    public async Task ShowAllRowsAsync()
    {
        if (_page.Total is not { } total || !await _view.ConfirmAllRowsAsync(total).ConfigureAwait(true))
        {
            return;
        }

        await ResizeToAsync(page => page.AllRows(), chosen: null, needsTotal: true).ConfigureAwait(true);
    }

    // The results pane read the page: its rows, and the run's time and cut for the status.
    public void PageRead(long rows, long milliseconds, bool truncated)
    {
        Finished = new PageRun(milliseconds, truncated);
        _page = _page with { Rows = rows };
    }

    public bool IsDeleted(int row) => Edits?.IsDeleted(row) == true;

    public EditRefusal? StartEdit(int row, int column, out string text) =>
        _rowEditing.StartEdit(row, column, out text);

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

    public EditRefusal? CommitEdit(int row, int column, string text) =>
        CommitEdit(row, column, new CellEdit.Text(text));

    // What a type's editor picked.
    public EditRefusal? CommitEdit(int row, int column, CellEdit edit) => _rowEditing.CommitEdit(row, column, edit);

    public bool CanSetValue(int row, int column, CellValueKind kind) => _rowEditing.CanSetValue(row, column, kind);

    public EditRefusal? SetValue(int row, int column, CellValueKind kind) => _rowEditing.SetValue(row, column, kind);

    public EditRefusal? AddRow(out int row) => _rowEditing.AddRow(out row);

    public EditRefusal? DuplicateRows(IReadOnlyList<int> rows, out int last) => _rowEditing.DuplicateRows(rows, out last);

    public EditRefusal? DeleteRows(IReadOnlyList<int> rows) => _rowEditing.DeleteRows(rows);

    public EditRefusal? RestoreRows(IReadOnlyList<int> rows) => _rowEditing.RestoreRows(rows);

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

    public Task PreviewAsync() => _rowEditing.PreviewAsync();

    // True once every change is written, or there was nothing to write.
    public Task<bool> SaveAsync() => _rowEditing.SaveAsync(ReadAfterSaveAsync);

    // Pending changes are asked about first: Save closes only once it saved, Don't save closes, Cancel keeps the tab.
    public async Task<bool> ConfirmCloseAsync(bool offerSave)
    {
        // A save in flight is waited for, never asked about halfway; what it left pending is asked about after.
        await _rowEditing.LastSave.ConfigureAwait(true);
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
            if (!await _rowEditing.SaveAsync(readAgain: null).ConfigureAwait(true))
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

    // The page in flight, its count, a structure read and a save stop or end before what they use is let go.
    private async Task CloseOnceAsync()
    {
        EndAutoRefresh();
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

    // A save on the way reads the page again without its total, so a move worked out from the total counts it first.
    private async Task<bool> MayMoveNowAsync(ReloadReason reason, bool needsTotal)
    {
        // Asked again after the count, since a cell can be edited while it runs.
        while (await MayReloadNowAsync(reason).ConfigureAwait(true))
        {
            if (!needsTotal || _page.Total is not null)
            {
                return true;
            }

            await _work.RunAsync(token => CountAsync(asked: true, token)).ConfigureAwait(true);
            if (_page.Total is null)
            {
                return false;
            }
        }

        return false;
    }

    private async Task PageToAsync(Func<TablePage, long> offset, bool keepsResumes = false, bool needsTotal = false)
    {
        if (await MayMoveNowAsync(ReloadReason.Page, needsTotal).ConfigureAwait(true))
        {
            await LoadAsync(offset(_page), keepsResumes: keepsResumes).ConfigureAwait(true);
        }
    }

    private async Task ResizeToAsync(Func<TablePage, TablePage> resized, int? chosen, bool needsTotal = false)
    {
        if (IsRunning)
        {
            return;
        }

        var page = resized(_page);
        var reloads = page.Size != _page.Size || page.Offset != _page.Offset;
        if (reloads)
        {
            if (!await MayMoveNowAsync(ReloadReason.PageSize, needsTotal).ConfigureAwait(true))
            {
                return;
            }

            // Worked out again, since a save on the way reads the page again and can change the total.
            page = resized(_page);
        }

        _chosenSize = chosen ?? page.Size;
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
        var (askedSort, askedFilter) = (_sort, Filter);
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

            if (_results.Outcome is QueryOutcome.Failed or QueryOutcome.TimedOut)
            {
                OfferReadAgain(askedSort, askedFilter, offset, recount);
            }

            // A read that brought no page back (refused, timed out or stopped) leaves the tab on what last read.
            if (_results.Outcome is not QueryOutcome.Completed && _results.RowCount == 0)
            {
                _sort = _shownSort;
                Filter = _shownFilter;
                _results.Sort = _shownSort;
                // Its rows too, since the next page is found from them.
                _page = shownPage;
                BindEdits();
                _view.UpdatePager();
                return;
            }

            _shownSort = _sort;
            _shownFilter = filter;
            // A filter the server failed on after some rows would fail again for every tab that opens the table.
            if (filter is null || _results.Outcome is not QueryOutcome.Failed)
            {
                _filters?.Remember(Table, filter);
            }

            // Rows came before the read stopped, and the grid shows them, so the tab is on their page.
            if (_results.Outcome is not QueryOutcome.Completed)
            {
                _page = _page with { Rows = _results.RowCount };
                BindEdits();
                _view.UpdatePager();
                return;
            }

            var next = read.NextPage?.Invoke();
            KeepResume(page.NextOffset, next);
            _page = _page with
            {
                Rows = _results.RowCount,
                EndsTable = !read.CanSeek && next is null,
                CutForSize = _results.SizeLimit is not null,
            };
            _hasLoaded = true;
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
                OfferReadAgain(askedSort, askedFilter, offset, recount);
                BindEdits();
            }
        }
        finally
        {
            SetRunning(false);
        }
    }

    // The tab went back to the sort and filter its rows were read with, so the ones that failed are set again.
    private void OfferReadAgain(GridSort sort, TableFilter? filter, long offset, bool recount) =>
        _view.OfferReadAgain(async () =>
        {
            if (await MayReloadNowAsync(ReloadReason.Refresh).ConfigureAwait(true))
            {
                _sort = sort;
                Filter = filter;
                await LoadAsync(offset, recount, keepsResumes: true).ConfigureAwait(true);
            }
        });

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
        BindEditsCore(notifyStateChanged: true);
    }

    private void BindEditsQuietly()
    {
        BindEditsCore(notifyStateChanged: false);
    }

    private void BindEditsCore(bool notifyStateChanged)
    {
        if (_tableEditor is not { } editor || _results.ResultSetCount == 0)
        {
            SetEdits(null, null, notifyStateChanged);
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
            SetEdits(null, null, notifyStateChanged);
            return;
        }

        var rows = (int)Math.Clamp(_results.RowCount, 0, int.MaxValue);
        SetEdits(new TableEdits(editor, shown, rows), shown, notifyStateChanged);
    }

    // Each change goes back as if typed on the row its key finds; a lock keeps every one, and the rest wait. A copied
    // row can hold an array or a blob no one can type, so the core says what a new row's cell takes back.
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
            (edits.IsAdded(row) || CellRefusal(edits, row, column) is null) && rows.Apply(row, column, edit) is null);
        _recovered = waiting;
        // Changes a save may have written wait for a reload or a discard before the next save, as here after one.
        if (uncertain)
        {
            _rowEditing.SaveBlocked = true;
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
        _rowEditing.SaveBlocked = false;
        if (_recoveredBlock)
        {
            _recoveredBlock = false;
            _view.ShowRecovered(0, WaitingChanges, saveBlocked: false);
        }
    }

    // A key column's stored values with their kinds, which name a row in the session file and find it again.
    private IReadOnlyList<StoredValue> ReadStoredValues(int column, int firstRow, int rowCount) =>
        _tableEditor!.GetStoredValues(_editsRows, column, firstRow, rowCount);

    private void SetEdits(TableEdits? edits, ResultSet? rows, bool notifyStateChanged = true)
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

        if (notifyStateChanged)
        {
            OnEditsChanged(this, EventArgs.Empty);
        }
        else
        {
            _view.ShowEdits();
        }
    }

    private void OnEditsChanged(object? sender, EventArgs e)
    {
        _view.ShowEdits();
        if (!_quietLoading)
        {
            StateChanged?.Invoke(this, EventArgs.Empty);
        }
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

    // Rows came and went, so the page is read again and the table counted again, without asking.
    private Task ReadAfterSaveAsync()
    {
        _page = _page with { Total = null, Estimate = null };
        return LoadAsync(_page.Offset, recount: true);
    }

    IRowEditView? IRowEditHost.View => _view;

    EditedRows? IRowEditHost.Rows => Edits is { } edits ? Rows(edits) : null;

    bool IRowEditHost.IsLocked => Lock is not null;

    bool IRowEditHost.HasPendingEdits => RowsHaveChanges;

    string IRowEditHost.EditedTable => Table.Name;

    string IRowEditHost.ConnectionName => _session.Name;

    EditRefusal? IRowEditHost.Refusal() => Refusal();

    // On disk before the first statement: an end while it runs leaves the edits blocked, not saved twice.
    void IRowEditHost.SaveStarting() => _view.WriteSessionNow();

    void IRowEditHost.EditsChanged() => OnEditsChanged(this, EventArgs.Empty);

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
