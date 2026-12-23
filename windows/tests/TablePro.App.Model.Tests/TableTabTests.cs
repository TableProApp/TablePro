using TablePro.DataGrid.Model;
using TablePro.Interop;

namespace TablePro.App.Model.Tests;

public sealed class TableTabTests
{
    private readonly FakeSession _session = new() { TableRows = 3_503 };
    private readonly FakeTableView _view = new();
    private readonly FakeResults _results = new();
    private readonly TableTab _tab;
    private AppSettings _settings = new();

    public TableTabTests()
    {
        _tab = New();
    }

    [Fact]
    public async Task AFullFirstPageCountsTheTableAndPagesToItsLastAndToAPageInIt()
    {
        await _tab.RunAsync();

        Assert.Equal(1_000, _tab.Page.Rows);
        Assert.Equal(3_503, _tab.Page.Total);
        Assert.Equal(4, _tab.Page.Count);

        await _tab.LastPageAsync();

        Assert.Equal(3_000, _tab.Page.Offset);
        Assert.Equal(503, _tab.Page.Rows);

        await _tab.GoToPageAsync(2);
        await _tab.GoToPageAsync(9);
        await _tab.PreviousPageAsync();
        await _tab.NextPageAsync();
        await _tab.FirstPageAsync();

        Assert.Equal<long>([0, 3_000, 1_000, 0, 1_000, 0], _session.Queries.Select(query => query.Offset));
        Assert.Equal(1, _session.Counts);
    }

    [Fact]
    public async Task AFirstPageThatIsNotFullIsTheWholeTableWithNoCount()
    {
        _session.TableRows = 347;

        await _tab.RunAsync();

        Assert.Equal(347, _tab.Page.Total);
        Assert.Equal(0, _session.Counts);
        Assert.False(_tab.Page.IsPaged);
    }

    [Fact]
    public async Task ARefreshCountsTheTableAgain()
    {
        await _tab.RunAsync();
        _session.TableRows = 4_000;

        await _tab.RefreshAsync();

        Assert.Equal(2, _session.Counts);
        Assert.Equal(4_000, _tab.Page.Total);
    }

    [Fact]
    public async Task ANewPageSizeKeepsThePageHoldingTheFirstRowAndTheSnapshotKeepsBoth()
    {
        await _tab.RunAsync();
        await _tab.GoToPageAsync(3);

        await _tab.ResizeAsync(500);

        Assert.Equal(500, _tab.Page.Size);
        Assert.Equal(2_000, _tab.Page.Offset);
        Assert.Equal(500, _session.Queries[^1].Limit);
        var snapshot = _tab.Snapshot();
        Assert.Equal(500, snapshot.PageSize);
        Assert.Equal(2_000, snapshot.Offset);
        var restored = New(snapshot);
        Assert.Equal(500, restored.Page.Size);
        Assert.Equal(2_000, restored.Page.Offset);
    }

    [Fact]
    public async Task ADefaultPageSizeChangedInSettingsAppliesFromThePageShown()
    {
        await _tab.RunAsync();
        await _tab.GoToPageAsync(2);
        _settings = new AppSettings { PageSize = 500 };

        await _tab.RefreshAsync();

        Assert.Equal(500, _tab.Page.Size);
        Assert.Equal(1_000, _tab.Page.Offset);
        Assert.Null(_tab.Snapshot().PageSize);
    }

    [Fact]
    public async Task AllRowsAsksFirstAndShowsTheCountedTableOnOnePage()
    {
        await _tab.RunAsync();
        _view.ShowsAllRows = false;

        await _tab.ShowAllRowsAsync();

        Assert.Equal(1_000, _tab.Page.Size);

        _view.ShowsAllRows = true;
        await _tab.ShowAllRowsAsync();

        Assert.Equal(3_503, _tab.Page.Size);
        Assert.Equal(0, _tab.Page.Offset);
        Assert.Equal(3_503, _tab.Snapshot().PageSize);
    }

    [Fact]
    public void ANewTabWrapsAsSettingsSayAndAnOpenTabNeverFollowsAChange()
    {
        Assert.False(_tab.WrapsText);

        _settings = new AppSettings { GridWrapText = true };
        var later = New();

        Assert.False(_tab.WrapsText);
        Assert.True(later.WrapsText);
        Assert.False(_tab.Snapshot().WrapText);
        Assert.True(later.Snapshot().WrapText);

        _settings = new AppSettings();

        Assert.True(later.WrapsText);
    }

    [Fact]
    public void ATabsOwnWrapChoiceIsKeptInItsSnapshotAndToldOnce()
    {
        var changes = 0;
        _tab.StateChanged += (_, _) => changes++;

        _tab.SetWrapsText(true);
        _tab.SetWrapsText(true);

        Assert.True(_tab.WrapsText);
        Assert.Equal(1, changes);
        Assert.True(_tab.Snapshot().WrapText);
    }

    [Fact]
    public void ARestoredTabKeepsItsWrapChoiceAndOneWithNoneReadsSettingsOnce()
    {
        _settings = new AppSettings { GridWrapText = true };
        var kept = New(new SessionTab { Kind = TabKind.Table, Title = "Artist", Table = "Artist", WrapText = false });
        var older = New(new SessionTab { Kind = TabKind.Table, Title = "Artist", Table = "Artist" });

        _settings = new AppSettings();

        Assert.False(kept.WrapsText);
        Assert.True(older.WrapsText);
        Assert.True(New(older.Snapshot()).WrapsText);
    }

    [Fact]
    public void ARestoredTabStartsAtThePageHoldingItsFirstRow()
    {
        var tab = New(new SessionTab
        {
            Kind = TabKind.Table,
            Title = "Artist",
            Table = "Artist",
            PageSize = 20,
            Offset = 45,
        });

        Assert.Equal(40, tab.Page.Offset);
        Assert.Equal(20, tab.Page.Size);
        Assert.True(tab.Shows(null, "Artist"));
        Assert.False(tab.Shows("main", "Artist"));
    }

    [Fact]
    public async Task OfTenRestoredTableTabsOnlyTheOneThatShowsReadsItsTable()
    {
        var saved = Enumerable.Range(1, 10)
            .Select(index => new SessionTab { Kind = TabKind.Table, Title = $"T{index}", Table = $"T{index}" })
            .ToList();
        var (restored, selected) = SessionTabs.Persisted(saved, 4);
        var tabs = restored
            .Select(tab => new TableTab(
                _session,
                new FakeTableView(),
                new FakeResults(),
                new TableName(tab.Schema, tab.Table!),
                tab.ObjectKindOr(ObjectKind.Table),
                () => _settings,
                tab))
            .ToList();

        await tabs[selected].ShowAsync();

        Assert.Equal(10, tabs.Count);
        Assert.Single(_session.Pages);
        Assert.Equal(1, _session.TableEditorOpens);
        Assert.Equal(1, _session.Counts);
        Assert.Equal(1_000, tabs[selected].Page.Rows);
    }

    [Fact]
    public async Task ATabReadsItsPageTheFirstTimeItShowsAndNotAgain()
    {
        await _tab.ShowAsync();
        await _tab.ShowAsync();

        Assert.Single(_session.Queries);
        Assert.Equal(1, _session.TableEditorOpens);
        Assert.Equal(1, _session.Counts);
    }

    [Fact]
    public async Task ARunBeforeTheTabFirstShowsCountsAsItsShow()
    {
        await _tab.RunAsync();
        await _tab.ShowAsync();

        Assert.Single(_session.Queries);
    }

    [Fact]
    public void ATabThatNeverShowedSavesThePageSizeOffsetAndFilterItWasRestoredWith()
    {
        var filter = new TableFilter(
            FilterCombinator.And,
            [new FilterRule("Name", FilterOperator.Contains, new FilterValue.One("AC"))],
            null);
        var tab = New(new SessionTab
        {
            Kind = TabKind.Table,
            Title = "Artist",
            Table = "Artist",
            PageSize = 20,
            Offset = 40,
            Filter = SavedFilter.From(filter),
        });

        var snapshot = tab.Snapshot();

        Assert.Equal(20, snapshot.PageSize);
        Assert.Equal(40, snapshot.Offset);
        Assert.Equal(FilterText.Of(filter), FilterText.Of(snapshot.Filter?.ToFilter()));
        Assert.Empty(_session.Queries);
    }

    [Fact]
    public async Task ATabClosedBeforeItShowedLetsItsSessionGoOnceAndReadsNothing()
    {
        await _tab.CloseAsync();
        await _tab.ShowAsync();

        Assert.Equal(1, _session.Releases);
        Assert.Empty(_session.Queries);
        Assert.Equal(0, _session.TableEditorOpens);
        Assert.Equal(0, _session.Counts);
        Assert.Equal(0, _session.Estimates);
    }

    [Fact]
    public async Task ASortReadsTheFirstPageInOrderAndARefusedOneKeepsTheShownSort()
    {
        await _tab.RunAsync();
        await _tab.NextPageAsync();
        var sort = new GridSort(1, SortDirection.Descending);

        await _tab.SortAsync(sort);

        var (sorted, _, offset) = _session.Queries[^1];
        Assert.Equal(new ColumnSort(1, false), sorted);
        Assert.Equal(0, offset);
        Assert.Equal(sort, _results.RunSort);

        _session.RefusesSort = true;
        await _tab.SortAsync(new GridSort(0, SortDirection.Ascending));

        Assert.Equal(sort, _results.Sort);
        Assert.Equal("error ffi.sort_unsupported", _results.Shown[^1]);
    }

    [Fact]
    public async Task ARefusedSortStaysOnThePageShown()
    {
        await _tab.RunAsync();
        await _tab.NextPageAsync();
        var shown = _tab.Page.Offset;
        _session.RefusesSort = true;

        await _tab.SortAsync(new GridSort(0, SortDirection.Ascending));

        Assert.True(shown > 0);
        Assert.Equal(shown, _tab.Page.Offset);
    }

    [Fact]
    public async Task ASortStoppedAfterItsFirstRowsIsOnThePageOfThoseRows()
    {
        await _tab.RunAsync();
        await _tab.NextPageAsync();
        var sort = new GridSort(1, SortDirection.Descending);
        _session.StopsAfter = 40;

        await _tab.SortAsync(sort);

        Assert.Equal(0, _tab.Page.Offset);
        Assert.Equal(40, _tab.Page.Rows);
        Assert.Equal(sort, _tab.ShownSort);

        _session.StopsAfter = null;
        await _tab.NextPageAsync();

        Assert.Equal(2, _tab.Page.Number);
        Assert.Equal(_tab.Page.Size, _tab.Page.Offset);
    }

    [Fact]
    public async Task ASortStoppedBeforeItsFirstRowKeepsTheNextPageOfOneCutForSize()
    {
        _session.CutAfter = 60;
        await _tab.RunAsync();
        _session.CutAfter = null;
        _session.StopsAfter = 0;

        await _tab.SortAsync(new GridSort(1, SortDirection.Descending));

        Assert.True(_tab.Page.HasNext);
        Assert.Equal(60, _tab.Page.NextOffset);
    }

    [Fact]
    public async Task ASortStoppedBeforeItsFirstRowStaysOnThePageShown()
    {
        await _tab.RunAsync();
        await _tab.NextPageAsync();
        var shown = _tab.Page.Offset;
        _session.StopsAfter = 0;

        await _tab.SortAsync(new GridSort(1, SortDirection.Descending));

        Assert.Equal(shown, _tab.Page.Offset);
        Assert.Equal(GridSort.None, _tab.ShownSort);
    }

    [Fact]
    public async Task ACopiedTabReadsItsPageInTheOrderOfTheFirst()
    {
        var sort = new GridSort(1, SortDirection.Descending);
        var copy = New(new SessionTab { Kind = TabKind.Table, Title = "Artist", Table = "Artist", Offset = 200, Sort = sort });

        await copy.ShowAsync();

        Assert.Equal(new ColumnSort(1, false), _session.Queries[^1].Sort);
        Assert.Equal(200, _session.Queries[^1].Offset);
        Assert.Equal(sort, copy.ShownSort);
    }

    [Fact]
    public async Task EveryReloadMayGoWhileTheTabHasNothingOfItsOwnToLose()
    {
        Assert.False(_tab.HasUnsavedChanges);
        Assert.Equal(TransactionState.Idle, _tab.Transaction);
        foreach (var reason in Enum.GetValues<ReloadReason>())
        {
            Assert.True(await _tab.MayReloadAsync(reason));
        }
    }

    [Fact]
    public async Task APageIsReadThroughTheSessionWithNoConnectionOfTheTabsOwn()
    {
        await _tab.RunAsync();

        Assert.Empty(_session.Editors);
        Assert.Single(_session.Pages);
        var (sort, limit, offset) = Assert.Single(_session.Queries);
        Assert.Null(sort);
        Assert.Equal(1_000, limit);
        Assert.Equal(0, offset);
    }

    [Fact]
    public async Task APageTheCoreSaysHasMoreRowsShowsAsCutEvenWhenFull()
    {
        await _tab.RunAsync();

        // An engine that pages on the server says when more rows follow a page.
        _tab.PageRead(1_000, 12, truncated: true);

        Assert.True(_tab.Finished?.Truncated);

        _tab.PageRead(1_000, 12, truncated: false);

        Assert.False(_tab.Finished?.Truncated);
        Assert.True(_tab.Page.HasNext);
    }

    [Fact]
    public async Task ATableTabClosedWhileItsTableEditorOpensLetsItsSessionGoOnceAndShowsNothing()
    {
        var opening = new Gate();
        _session.OpeningTableEditor = opening;

        var loading = _tab.RunAsync();
        await opening.Reached;
        await _tab.CloseAsync();
        await loading;

        Assert.Empty(_session.Queries);
        Assert.Equal(0, _session.TableEditor.Disposals);
        Assert.Equal(1, _session.Releases);
        Assert.Equal<string>(["clear"], _results.Shown);
    }

    [Fact]
    public async Task ATableTabClosedAsItsPageReadStartsStopsThatReadAndShowsNothing()
    {
        var querying = new Gate(honorsCancel: false);
        _session.Querying = querying;

        var loading = _tab.RunAsync();
        await querying.Reached;
        var closing = _tab.CloseAsync();
        var waited = !closing.IsCompleted;
        querying.Open();
        await closing;
        await loading;

        Assert.True(waited);
        var run = Assert.Single(_session.Pages);
        Assert.Equal(1, run.Cancels);
        Assert.Equal(1, run.Disposals);
        Assert.Equal(1, _session.TableEditor.Disposals);
        Assert.Equal(1, _session.Releases);
        Assert.Equal<string>(["clear"], _results.Shown);
    }

    [Fact]
    public async Task ATableTabClosedWhileItsPageIsReadStopsTheRunAndCountsNothing()
    {
        var reading = new Gate();
        _session.PageReading = reading;

        var loading = _tab.RunAsync();
        await reading.Reached;
        await _tab.CloseAsync();
        await loading;

        var run = Assert.Single(_session.Pages);
        Assert.Equal(1, run.Cancels);
        Assert.Equal(1, run.Disposals);
        Assert.Equal(1, _session.Releases);
        Assert.Equal(0, _session.Counts);
        Assert.Equal<string>(["run", "clear"], _results.Shown);
    }

    [Fact]
    public async Task ATableTabClosedWhileItCountsStopsTheCountAndLetsGoOnce()
    {
        var counting = new Gate();
        _session.Counting = counting;
        await _tab.RunAsync();
        await counting.Reached;
        var pagers = _view.Pagers.Count;

        await _tab.CloseAsync();

        Assert.Equal(1, Assert.Single(_session.Pages).Disposals);
        Assert.Equal(1, _session.Releases);
        Assert.Null(_tab.Page.Total);
        Assert.Equal(pagers, _view.Pagers.Count);
    }

    [Fact]
    public async Task ACountThatLandsAsTheTabClosesIsNotShown()
    {
        var counting = new Gate(honorsCancel: false);
        _session.Counting = counting;
        await _tab.RunAsync();
        var pagers = _view.Pagers.Count;

        var closing = _tab.CloseAsync();
        var waited = !closing.IsCompleted;
        counting.Open();
        await closing;

        Assert.True(waited);
        Assert.Null(_tab.Page.Total);
        Assert.Equal(pagers, _view.Pagers.Count);
        Assert.Equal(1, _session.Releases);
        Assert.Equal(1, Assert.Single(_session.Pages).Disposals);
    }

    [Fact]
    public async Task TheRowsShownGoWithTheClose()
    {
        var changes = 0;
        _tab.ShownRowsChanged += (_, _) => changes++;
        await _tab.RunAsync();

        await _tab.CloseAsync();
        await _tab.RunAsync();

        Assert.Equal(1, changes);
        Assert.Null(_tab.ShownRows);
        Assert.Single(_session.Queries);
    }

    private TableTab New(SessionTab? restore = null)
    {
        var tab = new TableTab(
            _session,
            _view,
            _results,
            new TableName(null, "Artist"),
            ObjectKind.Table,
            () => _settings,
            restore);
        _view.Tab = tab;
        return tab;
    }
}
