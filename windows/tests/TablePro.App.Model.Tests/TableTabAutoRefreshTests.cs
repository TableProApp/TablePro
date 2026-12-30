using TablePro.Interop;

namespace TablePro.App.Model.Tests;

public sealed class TableTabAutoRefreshTests
{
    private readonly FakeSession _session = new() { TableRows = 3_503 };
    private readonly FakeTableView _view = new();
    private readonly FakeResults _results = new();
    private readonly TableTab _tab;

    public TableTabAutoRefreshTests()
    {
        _session.Designer = new FakeTableDesigner(new TableDraft(
            null,
            "Artist",
            [
                new DraftColumn("ArtistId", "ArtistId", "INTEGER", false, true, false, string.Empty, null, null, null),
                new DraftColumn("Name", "Name", "TEXT", true, false, false, string.Empty, null, null, null),
            ],
            [],
            [],
            null));
        _tab = new TableTab(
            _session,
            _view,
            _results,
            new TableName(null, "Artist"),
            ObjectKind.Table,
            () => new AppSettings());
        _view.Tab = _tab;
    }

    [Fact]
    public void IntervalsAndNotesComeFromTheSharedCore()
    {
        Assert.Equal(
            [0UL, 5UL, 10UL, 30UL, 60UL, 300UL],
            TableAutoRefresh.Intervals.Select(TableAutoRefresh.Seconds).ToArray());
        Assert.False(TableAutoRefresh.IsOn(TableAutoRefreshInterval.Off));
        Assert.True(TableAutoRefresh.IsOn(TableAutoRefreshInterval.FiveSeconds));
        Assert.Equal(TableAutoRefreshInterval.OneMinute, TableAutoRefresh.FromSeconds(60));
        Assert.Null(TableAutoRefresh.FromSeconds(7));

        Assert.True(TableAutoRefresh.HasNote(TableAutoRefreshPause.Disconnected));
        Assert.True(TableAutoRefresh.HasNote(TableAutoRefreshPause.Editing));
        Assert.True(TableAutoRefresh.HasNote(TableAutoRefreshPause.UnkeyedSelection));
        Assert.False(TableAutoRefresh.HasNote(TableAutoRefreshPause.NotVisible));
        Assert.False(TableAutoRefresh.HasNote(TableAutoRefreshPause.OtherViewMode));
        Assert.False(TableAutoRefresh.HasNote(TableAutoRefreshPause.Interacting));
        Assert.False(TableAutoRefresh.HasNote(TableAutoRefreshPause.SafeModePrompt));
    }

    [Fact]
    public async Task TickReadsQuietlyWithoutRecountStalenessEditorReopenOrStateChanged()
    {
        await _tab.RunAsync();
        await _tab.LoadStructureAsync(refresh: false);
        await _tab.LoadFilterChoicesAsync();
        await _tab.LoadInfoAsync(refresh: false);
        var design = await _tab.OpenDesignAsync(new FakeDesignView());

        var queriesBefore = _session.Queries.Count;
        var countsBefore = _session.Counts;
        var editorsBefore = _session.Editors.Count;
        var stateChanges = 0;
        _tab.StateChanged += (_, _) => stateChanges++;
        var totalBefore = _tab.Page.Total;

        _tab.SetAutoRefreshInterval(TableAutoRefreshInterval.FiveSeconds);
        var keepRunning = await _tab.AutoRefreshTickAsync();

        Assert.True(keepRunning);
        Assert.Equal(queriesBefore + 1, _session.Queries.Count);
        Assert.Equal(1, _results.QuietRuns);
        Assert.Equal(countsBefore, _session.Counts);
        Assert.Equal(totalBefore, _tab.Page.Total);
        Assert.Equal(editorsBefore, _session.Editors.Count);
        Assert.Equal(0, stateChanges);
        Assert.False(design!.IsStale);
        Assert.Equal(TableAutoRefreshInterval.FiveSeconds, _tab.AutoRefreshInterval);
        Assert.Null(_tab.AutoRefreshPause);
    }

    [Fact]
    public async Task OpenEditorPausesWithoutQueryingOrCommittingAndBeatsUnsavedWork()
    {
        await _tab.RunAsync();
        var committed = 0;
        _view.HasOpenEdit = true;
        _view.OnCommit = () => committed++;
        _tab.SetAutoRefreshInterval(TableAutoRefreshInterval.FiveSeconds);
        var queriesBefore = _session.Queries.Count;

        var keepRunning = await _tab.AutoRefreshTickAsync();

        Assert.True(keepRunning);
        Assert.Equal(queriesBefore, _session.Queries.Count);
        Assert.Equal(0, committed);
        Assert.Equal(TableAutoRefreshPause.Editing, _tab.AutoRefreshPause);
        Assert.Equal(TableAutoRefreshInterval.FiveSeconds, _tab.AutoRefreshInterval);
    }

    [Fact]
    public async Task TransientUiPausesWithoutShowingANote()
    {
        await _tab.RunAsync();
        _view.AutoRefreshHost = new AutoRefreshHostState { GridHoldsTransientUi = true };
        _tab.SetAutoRefreshInterval(TableAutoRefreshInterval.FiveSeconds);
        var queriesBefore = _session.Queries.Count;

        var keepRunning = await _tab.AutoRefreshTickAsync();

        Assert.True(keepRunning);
        Assert.Equal(queriesBefore, _session.Queries.Count);
        Assert.Null(_tab.AutoRefreshPause);
    }

    [Fact]
    public async Task ValueWindowOpenPausesWithItsNote()
    {
        await _tab.RunAsync();
        _view.AutoRefreshHost = new AutoRefreshHostState { InspectorHoldsValueWindow = true };
        _tab.SetAutoRefreshInterval(TableAutoRefreshInterval.FiveSeconds);
        var queriesBefore = _session.Queries.Count;

        var keepRunning = await _tab.AutoRefreshTickAsync();

        Assert.True(keepRunning);
        Assert.Equal(queriesBefore, _session.Queries.Count);
        Assert.Equal(TableAutoRefreshPause.ValueWindowOpen, _tab.AutoRefreshPause);
    }

    [Fact]
    public async Task MidReadEditorOrTransientUiDropsRowsAndNextTickApplies()
    {
        await _tab.RunAsync();
        _tab.SetAutoRefreshInterval(TableAutoRefreshInterval.FiveSeconds);
        _results.OnQuietRead = () => _view.AutoRefreshHost = new AutoRefreshHostState { InspectorHoldsValueWindow = true };

        var keepFirst = await _tab.AutoRefreshTickAsync();

        Assert.True(keepFirst);
        Assert.Equal(1, _results.QuietRuns);
        Assert.Equal(1, _results.QuietDropped);
        Assert.Equal(TableAutoRefreshInterval.FiveSeconds, _tab.AutoRefreshInterval);

        _results.OnQuietRead = null;
        _view.AutoRefreshHost = new AutoRefreshHostState();
        var keepSecond = await _tab.AutoRefreshTickAsync();

        Assert.True(keepSecond);
        Assert.Equal(2, _results.QuietRuns);
        Assert.Equal(1, _results.QuietDropped);
    }

    [Fact]
    public async Task MidReadOpenEditDropsRows()
    {
        await _tab.RunAsync();
        _tab.SetAutoRefreshInterval(TableAutoRefreshInterval.FiveSeconds);
        _results.OnQuietRead = () => _view.HasOpenEdit = true;

        var keepRunning = await _tab.AutoRefreshTickAsync();

        Assert.True(keepRunning);
        Assert.Equal(1, _results.QuietDropped);
        Assert.Equal(TableAutoRefreshInterval.FiveSeconds, _tab.AutoRefreshInterval);
    }

    [Fact]
    public async Task DisconnectedWaitsWithNoteAndRunsNothing()
    {
        await _tab.RunAsync();
        _view.AutoRefreshHost = new AutoRefreshHostState { IsConnected = false };
        _tab.SetAutoRefreshInterval(TableAutoRefreshInterval.FiveSeconds);
        var queriesBefore = _session.Queries.Count;

        var keepRunning = await _tab.AutoRefreshTickAsync();

        Assert.True(keepRunning);
        Assert.Equal(queriesBefore, _session.Queries.Count);
        Assert.Equal(TableAutoRefreshPause.Disconnected, _tab.AutoRefreshPause);
    }

    [Fact]
    public async Task OpenTransactionWaitsWithNoteAndRunsNothing()
    {
        await _tab.RunAsync();
        _view.AutoRefreshHost = new AutoRefreshHostState { HoldsTransaction = true };
        _tab.SetAutoRefreshInterval(TableAutoRefreshInterval.FiveSeconds);
        var queriesBefore = _session.Queries.Count;

        var keepRunning = await _tab.AutoRefreshTickAsync();

        Assert.True(keepRunning);
        Assert.Equal(queriesBefore, _session.Queries.Count);
        Assert.Equal(TableAutoRefreshPause.OpenTransaction, _tab.AutoRefreshPause);
    }

    [Fact]
    public async Task HiddenOrUnselectedWaitsWithoutNote()
    {
        await _tab.RunAsync();
        _tab.SetAutoRefreshInterval(TableAutoRefreshInterval.FiveSeconds);

        _view.AutoRefreshHost = new AutoRefreshHostState { WindowIsVisible = false };
        Assert.True(await _tab.AutoRefreshTickAsync());
        Assert.Null(_tab.AutoRefreshPause);

        _view.AutoRefreshHost = new AutoRefreshHostState { IsSelectedInWindow = false };
        Assert.True(await _tab.AutoRefreshTickAsync());
        Assert.Null(_tab.AutoRefreshPause);
        Assert.Equal(0, _results.QuietRuns);
    }

    [Fact]
    public async Task FailedTickStopsAutoRefreshAndLeavesInlineError()
    {
        await _tab.RunAsync();
        _tab.SetAutoRefreshInterval(TableAutoRefreshInterval.FiveSeconds);
        _session.QueryFailure = Errors.Of("driver.failed");

        var keepRunning = await _tab.AutoRefreshTickAsync();

        Assert.False(keepRunning);
        Assert.Equal(TableAutoRefreshInterval.Off, _tab.AutoRefreshInterval);
        Assert.Null(_tab.AutoRefreshPause);
        Assert.Contains("error driver.failed", _results.Shown);
    }

    [Fact]
    public async Task UnkeyedSelectionPausesAndKeyedSelectionRefreshes()
    {
        await _tab.RunAsync();
        _tab.SetAutoRefreshInterval(TableAutoRefreshInterval.FiveSeconds);
        _view.AutoRefreshHost = new AutoRefreshHostState { HasSelection = true };

        Assert.True(await _tab.AutoRefreshTickAsync());
        Assert.Equal(1, _results.QuietRuns);

        _session.TableEditor.Columns =
        [
            new("Id", Editable: true, EditableInNewRow: true, CellEdit.Null.Instance, Nullable: true, PrimaryKey: false, TakesEmpty: true, TakesDefault: false),
        ];
        Assert.True(await _tab.AutoRefreshTickAsync());
        Assert.Equal(1, _results.QuietRuns);
        Assert.Equal(TableAutoRefreshPause.UnkeyedSelection, _tab.AutoRefreshPause);
    }

    [Fact]
    public void PrimaryKeySelectionCaptureAndMatchFollowsCompositeKeysAcrossReordering()
    {
        var editor = new FakeTableEditor
        {
            Columns =
            [
                new("tenant", Editable: false, EditableInNewRow: false, CellEdit.ServerDefault.Instance, Nullable: false, PrimaryKey: true, TakesEmpty: false, TakesDefault: false),
                new("id", Editable: false, EditableInNewRow: false, CellEdit.ServerDefault.Instance, Nullable: false, PrimaryKey: true, TakesEmpty: false, TakesDefault: false),
                new("name", Editable: true, EditableInNewRow: true, CellEdit.Null.Instance, Nullable: true, PrimaryKey: false, TakesEmpty: true, TakesDefault: false),
            ],
        };
        var before = new (string Tenant, string Id)[] { ("a", "1"), ("a", "2"), ("b", "3") };
        editor.Values = (row, column) => column switch
        {
            0 => new StoredValue(ValueKind.Text, before[row].Tenant),
            1 => new StoredValue(ValueKind.Integer, before[row].Id),
            _ => new StoredValue(ValueKind.Text, "name"),
        };

        var captured = TableTab.CaptureRowKeys(editor, rows: null, [1, 2]);
        Assert.NotNull(captured);

        var after = new (string Tenant, string Id)[] { ("b", "3"), ("c", "9"), ("a", "1") };
        editor.Values = (row, column) => column switch
        {
            0 => new StoredValue(ValueKind.Text, after[row].Tenant),
            1 => new StoredValue(ValueKind.Integer, after[row].Id),
            _ => new StoredValue(ValueKind.Text, "name"),
        };

        var matched = TableTab.MatchRowKeys(editor, rows: null, after.Length, captured);
        Assert.Equal([0], matched);
    }

    [Fact]
    public async Task ManualRefreshSignalsTimerReset()
    {
        await _tab.RunAsync();
        var resets = 0;
        _tab.AutoRefreshResetRequested += (_, _) => resets++;

        await _tab.RefreshAsync();

        Assert.Equal(1, resets);
    }

    [Fact]
    public async Task IntervalIsSessionOnlyAndResetsOnClose()
    {
        await _tab.RunAsync();
        _tab.SetAutoRefreshInterval(TableAutoRefreshInterval.ThirtySeconds);

        var snapshot = _tab.Snapshot();
        var reopened = new TableTab(
            new FakeSession(),
            new FakeTableView(),
            new FakeResults(),
            new TableName(null, "Artist"),
            ObjectKind.Table,
            () => new AppSettings(),
            snapshot);
        Assert.Equal(TableAutoRefreshInterval.Off, reopened.AutoRefreshInterval);

        await _tab.CloseAsync();
        Assert.Equal(TableAutoRefreshInterval.Off, _tab.AutoRefreshInterval);
        Assert.Null(_tab.AutoRefreshPause);
    }

    [Fact]
    public async Task MidReadDropKeepsPreviousRunAliveAndDisposesDroppedRun()
    {
        await _tab.RunAsync();
        var initialRun = _session.Pages[^1];
        _tab.SetAutoRefreshInterval(TableAutoRefreshInterval.FiveSeconds);
        _results.OnQuietRead = () => _view.AutoRefreshHost = new AutoRefreshHostState { InspectorHoldsValueWindow = true };

        var keepFirst = await _tab.AutoRefreshTickAsync();
        var droppedRun = _session.Pages[^1];

        Assert.True(keepFirst);
        Assert.Equal(0, initialRun.Disposals);
        Assert.Equal(1, droppedRun.Cancels);
        Assert.Equal(1, droppedRun.Disposals);

        _results.OnQuietRead = null;
        _view.AutoRefreshHost = new AutoRefreshHostState();
        var keepSecond = await _tab.AutoRefreshTickAsync();
        var appliedRun = _session.Pages[^1];

        Assert.True(keepSecond);
        Assert.Equal(1, initialRun.Disposals);
        Assert.Equal(0, appliedRun.Disposals);
    }

    [Fact]
    public void MatchRowKeysHandlesDuplicateKeysAndDeletedRows()
    {
        var editor = new FakeTableEditor
        {
            Columns =
            [
                new("id", Editable: false, EditableInNewRow: false, CellEdit.ServerDefault.Instance, Nullable: false, PrimaryKey: true, TakesEmpty: false, TakesDefault: false),
            ],
        };
        var before = new[] { "1", "2" };
        editor.Values = (row, _) => new StoredValue(ValueKind.Integer, before[row]);
        var captured = TableTab.CaptureRowKeys(editor, rows: null, [0]);
        Assert.NotNull(captured);

        var withDuplicates = new[] { "3", "1", "1", "4" };
        editor.Values = (row, _) => new StoredValue(ValueKind.Integer, withDuplicates[row]);
        Assert.Equal([1, 2], TableTab.MatchRowKeys(editor, rows: null, withDuplicates.Length, captured));

        var deleted = new[] { "3", "4" };
        editor.Values = (row, _) => new StoredValue(ValueKind.Integer, deleted[row]);
        Assert.Empty(TableTab.MatchRowKeys(editor, rows: null, deleted.Length, captured));
    }

    [Fact]
    public async Task AutoRefreshChangedDoesNotFireRedundantly()
    {
        await _tab.RunAsync();
        var changes = 0;
        _tab.AutoRefreshChanged += (_, _) => changes++;

        _tab.SetAutoRefreshInterval(TableAutoRefreshInterval.FiveSeconds);
        Assert.Equal(1, changes);

        _tab.SetAutoRefreshInterval(TableAutoRefreshInterval.FiveSeconds);
        Assert.Equal(1, changes);

        _view.AutoRefreshHost = new AutoRefreshHostState { IsConnected = false };
        Assert.True(await _tab.AutoRefreshTickAsync());
        Assert.Equal(2, changes);

        Assert.True(await _tab.AutoRefreshTickAsync());
        Assert.Equal(2, changes);
    }
}
