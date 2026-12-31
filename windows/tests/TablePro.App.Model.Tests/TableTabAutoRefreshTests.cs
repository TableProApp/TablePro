using TablePro.DataGrid.Model;
using TablePro.Interop;

namespace TablePro.App.Model.Tests;

public sealed class TableTabAutoRefreshTests
{
    private static readonly TableFilter s_byName = new(
        FilterCombinator.And, [new FilterRule("Name", FilterOperator.Equal, new FilterValue.One("Accept"))], null);

    private readonly FakeSession _session = new() { TableRows = 3_503, FilteredRows = 2 };
    private readonly FakeTableView _view = new();
    private readonly FakeResults _results = new();
    private readonly TableTab _tab;

    public TableTabAutoRefreshTests()
    {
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
    public async Task ATickReadsThePageShownAgainWithItsSortAndFilterAndCountsNothing()
    {
        _session.FilteredRows = 2_500;
        await _tab.ApplyFilterAsync(s_byName);
        await _tab.SortAsync(new GridSort(1, SortDirection.Descending));
        await _tab.NextPageAsync();
        _tab.SetAutoRefreshInterval(TableAutoRefreshInterval.FiveSeconds);
        var (reads, counts) = (_session.Queries.Count, _session.Counts);

        await _tab.AutoRefreshTickAsync();

        Assert.Equal(reads + 1, _session.Queries.Count);
        Assert.Equal(_session.Queries[^2], _session.Queries[^1]);
        Assert.Same(s_byName, _session.PageFilters[^1]);
        Assert.Equal("in place", _results.Shown[^1]);
        Assert.Equal(counts, _session.Counts);
        Assert.Equal(1_000, _tab.Page.Offset);
        Assert.Equal(2_500, _tab.Page.Total);
        Assert.Equal(1, _session.Pages[^2].Disposals);
        Assert.Equal(0, _session.Pages[^1].Disposals);
        Assert.True(_tab.AcceptsEdits);
    }

    [Theory]
    [InlineData("disconnected", TableAutoRefreshPause.Disconnected)]
    [InlineData("transaction", TableAutoRefreshPause.OpenTransaction)]
    [InlineData("drop waiting for Save", TableAutoRefreshPause.UnsavedChanges)]
    [InlineData("edit", TableAutoRefreshPause.UnsavedChanges)]
    [InlineData("open editor", TableAutoRefreshPause.Editing)]
    [InlineData("selection without a key", TableAutoRefreshPause.UnkeyedSelection)]
    [InlineData("other tab", null)]
    [InlineData("hidden window", null)]
    [InlineData("structure", null)]
    [InlineData("menu", null)]
    [InlineData("drag", null)]
    public async Task ATickReadsNothingWhileTheTabIsHeldAndTheNextOneReadsAgain(string hold, TableAutoRefreshPause? note)
    {
        await StartAsync();
        var reads = _session.Queries.Count;
        Hold(hold);

        await _tab.AutoRefreshTickAsync();

        Assert.Equal(reads, _session.Queries.Count);
        Assert.Equal(note, _tab.AutoRefreshPause);
        Assert.Equal(TableAutoRefreshInterval.FiveSeconds, _tab.AutoRefreshInterval);

        Release(hold);
        await _tab.AutoRefreshTickAsync();

        Assert.Equal(reads + 1, _session.Queries.Count);
        Assert.Null(_tab.AutoRefreshPause);
        Assert.Single(_results.Placed);
    }

    [Theory]
    [InlineData("disconnected")]
    [InlineData("transaction")]
    [InlineData("drop waiting for Save")]
    [InlineData("edit")]
    [InlineData("open editor")]
    [InlineData("selection without a key")]
    [InlineData("other tab")]
    [InlineData("menu")]
    [InlineData("drag")]
    public async Task RowsThatArriveWhileTheTabIsHeldAreDropped(string hold)
    {
        await StartAsync();
        var shown = _session.Pages[^1];
        var (tick, reading) = await TickToTheReadAsync();
        Hold(hold);

        reading.Open();
        await tick;

        Assert.Empty(_results.Placed);
        Assert.Equal(0, shown.Disposals);
        Assert.Equal(1, _session.Pages[^1].Disposals);
        Assert.Equal(TableAutoRefreshInterval.FiveSeconds, _tab.AutoRefreshInterval);
        Assert.Equal(hold is "edit" or "open editor", _tab.HasUnsavedChanges);
    }

    [Theory]
    [InlineData("page")]
    [InlineData("sort")]
    [InlineData("filter")]
    [InlineData("refresh")]
    [InlineData("save")]
    public async Task WhatTheUserAsksForDuringAReadRunsAtOnceAndItsRowsStay(string asked)
    {
        await StartAsync();
        var (tick, _) = await TickToTheReadAsync();
        var dropped = _session.Pages[^1];
        _session.PageReading = null;

        switch (asked)
        {
            case "page":
                await _tab.NextPageAsync();
                break;
            case "sort":
                await _tab.SortAsync(new GridSort(1, SortDirection.Ascending));
                break;
            case "filter":
                await _tab.ApplyFilterAsync(s_byName);
                break;
            case "refresh":
                await _tab.RefreshAsync();
                break;
            default:
                Assert.Null(_tab.CommitEdit(1, 1, "Accept II"));
                Assert.True(await _tab.SaveAsync());
                break;
        }

        await tick;

        Assert.NotSame(dropped, _session.Pages[^1]);
        Assert.Equal(1, dropped.Disposals);
        Assert.Equal(0, _session.Pages[^1].Disposals);
        Assert.Empty(_results.Placed);
        Assert.Equal(TableAutoRefreshInterval.FiveSeconds, _tab.AutoRefreshInterval);
    }

    [Theory]
    [InlineData("tab left")]
    [InlineData("off")]
    [InlineData("close")]
    public async Task ARefreshNobodyWaitsForStopsItsRead(string ended)
    {
        await StartAsync();
        var (tick, _) = await TickToTheReadAsync();

        switch (ended)
        {
            case "tab left":
                _tab.StopReadInPlace();
                break;
            case "off":
                _tab.SetAutoRefreshInterval(TableAutoRefreshInterval.Off);
                break;
            default:
                await _tab.CloseAsync();
                break;
        }

        await tick;

        Assert.Equal(1, _session.Pages[^1].Disposals);
        Assert.Empty(_results.Placed);
        Assert.DoesNotContain("read failed", _results.Shown);
    }

    [Fact]
    public async Task ATickDuringAReadStartsNoOther()
    {
        await StartAsync();
        var (tick, reading) = await TickToTheReadAsync();
        var reads = _session.Queries.Count;

        await _tab.AutoRefreshTickAsync();

        Assert.Equal(reads, _session.Queries.Count);
        reading.Open();
        await tick;
        Assert.Single(_results.Placed);
    }

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public async Task AFailedReadKeepsTheRowsOffersAnotherTryAndTurnsAutoRefreshOff(bool someRowsCame)
    {
        await StartAsync();
        var (shown, page, edits) = (_session.Pages[^1], _tab.Page, _tab.Edits);
        if (someRowsCame)
        {
            _session.StopsAfter = 40;
            _session.StoppedAs = new QueryOutcome.Failed(Errors.Of("driver.failed"));
        }
        else
        {
            _session.QueryFailure = Errors.Of("driver.failed");
        }

        await _tab.AutoRefreshTickAsync();

        Assert.Equal("read failed", _results.Shown[^1]);
        Assert.Equal(TableAutoRefreshInterval.Off, _tab.AutoRefreshInterval);
        Assert.Empty(_results.Placed);
        Assert.Equal(page, _tab.Page);
        Assert.Same(edits, _tab.Edits);
        Assert.Equal(0, shown.Disposals);

        _session.StopsAfter = null;
        _session.QueryFailure = null;
        Assert.NotNull(_view.ReadAgain);
        await _view.ReadAgain();
        Assert.Equal(1_000, _tab.Page.Rows);
    }

    [Fact]
    public async Task AReadTheServerStoppedLeavesTheNextTickToTry()
    {
        await StartAsync();
        _session.StopsAfter = 40;

        await _tab.AutoRefreshTickAsync();

        Assert.Empty(_results.Placed);
        Assert.Equal(1_000, _tab.Page.Rows);
        Assert.Equal(TableAutoRefreshInterval.FiveSeconds, _tab.AutoRefreshInterval);
    }

    [Fact]
    public async Task TheLastPageGivesTheTotalAsTheTableGrowsAndShrinks()
    {
        await _tab.RunAsync();
        await _tab.LastPageAsync();
        _tab.SetAutoRefreshInterval(TableAutoRefreshInterval.FiveSeconds);

        _session.TableRows = 3_600;
        await _tab.AutoRefreshTickAsync();
        Assert.Equal(600, _tab.Page.Rows);
        Assert.Equal(3_600, _tab.Page.Total);

        _session.TableRows = 3_100;
        await _tab.AutoRefreshTickAsync();
        Assert.Equal(100, _tab.Page.Rows);
        Assert.Equal(3_100, _tab.Page.Total);

        // A page filled past the total the count gave: the table grew, and nobody counted by how much.
        _session.TableRows = 9_000;
        await _tab.AutoRefreshTickAsync();
        Assert.Equal(1_000, _tab.Page.Rows);
        Assert.Null(_tab.Page.Total);
        Assert.True(_tab.Page.HasNext);
    }

    [Fact]
    public async Task TheViewAndTheSelectionFollowTheirRowsByKey()
    {
        _session.TableRows = 3;
        await StartAsync();
        string[] shown = ["a", "b", "c"];
        string[] next = ["c", "a", "b"];
        var reads = 0;
        _session.TableEditor.Values = (row, _) =>
        {
            // The rows shown are read before the ones that replace them.
            reads += row == 0 ? 1 : 0;
            return new StoredValue(ValueKind.Text, (reads == 1 ? shown : next)[row]);
        };
        _results.Place = new GridPlace(FirstRow: 1, AnchorRow: 0, FocusRow: 1, SelectionKind.Rows);

        await _tab.AutoRefreshTickAsync();

        Assert.Equal(new GridPlace(2, 1, 2, SelectionKind.Rows), Assert.Single(_results.Placed));
    }

    [Fact]
    public async Task OnlyARefreshOrAnotherIntervalStartsTheWaitOver()
    {
        await StartAsync();
        var restarts = 0;
        _tab.AutoRefreshRestarted += (_, _) => restarts++;

        await _tab.AutoRefreshTickAsync();
        await _tab.NextPageAsync();
        Assert.Equal(0, restarts);

        await _tab.RefreshAsync();
        Assert.Equal(1, restarts);

        _tab.SetAutoRefreshInterval(TableAutoRefreshInterval.OneMinute);
        Assert.Equal(2, restarts);
    }

    private async Task StartAsync()
    {
        await _tab.RunAsync();
        _tab.SetAutoRefreshInterval(TableAutoRefreshInterval.FiveSeconds);
    }

    private async Task<(Task Tick, Gate Reading)> TickToTheReadAsync()
    {
        var reading = new Gate();
        _session.PageReading = reading;
        var tick = _tab.AutoRefreshTickAsync();
        // A tick that fails before it reads never reaches the gate.
        await await Task.WhenAny(reading.Reached, tick);
        return (tick, reading);
    }

    private void Hold(string hold)
    {
        var host = _view.AutoRefreshHost;
        switch (hold)
        {
            case "edit":
                Assert.Null(_tab.CommitEdit(1, 1, "Accept II"));
                break;
            case "open editor":
                _view.HasOpenEdit = true;
                break;
            case "selection without a key":
                _session.TableEditor.Columns = [_session.TableEditor.Columns[1]];
                _view.AutoRefreshHost = host with { HasSelection = true };
                break;
            default:
                _view.AutoRefreshHost = hold switch
                {
                    "disconnected" => host with { IsConnected = false },
                    "transaction" => host with { HoldsTransaction = true },
                    "drop waiting for Save" => host with { HasPendingDrops = true },
                    "other tab" => host with { IsSelected = false },
                    "hidden window" => host with { WindowIsVisible = false },
                    "structure" => host with { ShowsRows = false },
                    "menu" => host with { HasOpenPopup = true },
                    "drag" => host with { IsDragging = true },
                    _ => throw new ArgumentOutOfRangeException(nameof(hold), hold, null),
                };
                break;
        }
    }

    private void Release(string hold)
    {
        _view.HasOpenEdit = false;
        _view.AutoRefreshHost = new FakeTableView().AutoRefreshHost;
        if (hold == "edit")
        {
            _tab.Edits?.Discard();
        }
    }
}
