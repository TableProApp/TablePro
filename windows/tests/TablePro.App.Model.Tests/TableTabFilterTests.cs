using TablePro.DataGrid.Model;
using TablePro.Interop;

namespace TablePro.App.Model.Tests;

public sealed class TableTabFilterTests
{
    private static readonly TableFilter ByName = new(
        FilterCombinator.And,
        [new FilterRule("Name", FilterOperator.Contains, new FilterValue.One("AC"))],
        null);

    private static readonly TableFilter ById = new(
        FilterCombinator.And,
        [new FilterRule("ArtistId", FilterOperator.Equal, new FilterValue.One("1"))],
        null);

    private readonly FakeSession _session = new() { TableRows = 3_503, FilteredRows = 1_200 };
    private readonly FakeTableView _view = new();
    private readonly FakeResults _results = new();
    private readonly TableTab _tab;

    public TableTabFilterTests()
    {
        _tab = New();
    }

    [Fact]
    public async Task AFilterReadsFromTheFirstPageAndCountsTheRowsItPicks()
    {
        await _tab.RunAsync();
        await _tab.NextPageAsync();

        await _tab.ApplyFilterAsync(ByName);

        Assert.Same(ByName, _tab.Filter);
        Assert.Equal(0, _tab.Page.Offset);
        Assert.Equal(0, _session.Queries[^1].Offset);
        Assert.Same(ByName, _session.PageFilters[^1]);
        Assert.Equal<TableFilter?>([null, ByName], _session.CountFilters);
        Assert.Equal(1_200, _tab.Page.Total);

        await _tab.ApplyFilterAsync(null);

        Assert.Null(_tab.Filter);
        Assert.Null(_session.PageFilters[^1]);
        Assert.Equal(3_503, _tab.Page.Total);
    }

    [Fact]
    public async Task AFilterThatPicksLessThanAPageHasItsTotalWithNoCount()
    {
        _session.FilteredRows = 40;
        await _tab.RunAsync();

        await _tab.ApplyFilterAsync(ByName);

        Assert.Equal(40, _tab.Page.Total);
        Assert.Equal<TableFilter?>([null], _session.CountFilters);
        Assert.False(_tab.Page.IsPaged);
    }

    [Fact]
    public async Task AFilterWithNoRuleAndNoSqlReadsTheWholeTable()
    {
        await _tab.ApplyFilterAsync(new TableFilter(FilterCombinator.Or, [], "  "));

        Assert.Null(_tab.Filter);
        Assert.Null(Assert.Single(_session.PageFilters));
        Assert.Null(_tab.Snapshot().Filter);
    }

    [Fact]
    public async Task AFilterAsksBeforeDiscardingPendingEditsAndANoKeepsThemAndTheFilterShown()
    {
        await _tab.RunAsync();
        _tab.CommitEdit(0, 1, "changed");
        _view.ReloadAnswer = SaveBeforeClose.Cancel;

        await _tab.ApplyFilterAsync(ByName);

        Assert.Equal<ReloadReason>([ReloadReason.Filter], _view.ReloadsAsked);
        Assert.Null(_tab.Filter);
        Assert.Single(_session.Queries);
        Assert.True(_tab.HasUnsavedChanges);

        _view.ReloadAnswer = SaveBeforeClose.DontSave;
        await _tab.ApplyFilterAsync(ByName);

        Assert.Same(ByName, _tab.Filter);
        Assert.Equal(2, _session.Queries.Count);
        Assert.False(_tab.HasUnsavedChanges);
    }

    [Fact]
    public async Task AFilterTheCoreRefusesKeepsTheOneShownAndSaysWhy()
    {
        await _tab.ApplyFilterAsync(ByName);
        _session.RefusesFilter = true;
        var gone = new TableFilter(
            FilterCombinator.And,
            [new FilterRule("Gone", FilterOperator.Equal, new FilterValue.One("1"))],
            null);

        await _tab.ApplyFilterAsync(gone);

        Assert.Same(ByName, _tab.Filter);
        Assert.Equal("error filter.unknown_column", _results.Shown[^1]);
        Assert.Equal(1_200, _tab.Page.Total);
        Assert.False(_tab.IsRunning);
        Assert.NotNull(_tab.Edits);
        Assert.Equal(FilterText.Of(ByName), FilterText.Of(_tab.Snapshot().Filter?.ToFilter()));
    }

    public static TheoryData<string> EndingsWithNoPage => ["failed", "cancelled", "timed out"];

    [Theory]
    [MemberData(nameof(EndingsWithNoPage))]
    public async Task AFilteredReadThatBringsNoPageLeavesTheFilterAndThePageAsTheyWere(string ending)
    {
        await _tab.ApplyFilterAsync(ByName);
        var shown = _tab.Page;
        _session.FilteredReadEnds = ending switch
        {
            "failed" => new QueryOutcome.Failed(Errors.Of("operation.sql")),
            "cancelled" => new QueryOutcome.Cancelled(),
            _ => new QueryOutcome.TimedOut(ServerCancelled: true),
        };
        var raw = new TableFilter(FilterCombinator.And, [], "no_such_function(Name)");

        await _tab.ApplyFilterAsync(raw);

        Assert.Same(ByName, _tab.Filter);
        Assert.Equal(FilterText.Of(ByName), FilterText.Of(_tab.Snapshot().Filter?.ToFilter()));
        Assert.Equal(shown.Offset, _tab.Page.Offset);
        Assert.Equal(1_200, _tab.Page.Total);
        Assert.False(_tab.IsRunning);

        _session.FilteredReadEnds = null;
        await _tab.RefreshAsync();

        Assert.Equal(FilterText.Of(ByName), FilterText.Of(_session.PageFilters[^1]));
    }

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public async Task AReadThatFailedIsOfferedAgainWithItsOwnFilterAndSort(bool timedOut)
    {
        await _tab.ApplyFilterAsync(ByName);
        Assert.Null(_view.ReadAgain);
        _session.FilteredReadEnds = timedOut
            ? new QueryOutcome.TimedOut(ServerCancelled: true)
            : new QueryOutcome.Failed(Errors.Of("operation.sql"));
        var raw = new TableFilter(FilterCombinator.And, [], "length(Name) > 3");
        await _tab.ApplyFilterAsync(raw);
        Assert.Same(ByName, _tab.Filter);

        _session.FilteredReadEnds = null;
        await _view.ReadAgain!();

        Assert.Same(raw, _tab.Filter);
        Assert.Same(raw, _session.PageFilters[^1]);
        Assert.Same(raw, _session.CountFilters[^1]);

        _session.QueryFailure = Errors.Of("ffi.not_connected");
        var sort = new GridSort(1, SortDirection.Descending);
        await _tab.SortAsync(sort);
        _session.QueryFailure = null;
        await _view.ReadAgain!();

        Assert.Equal(new ColumnSort(1, false), _session.Queries[^1].Sort);
        Assert.Equal(sort, _results.RunSort);
        Assert.Same(raw, _tab.Filter);
    }

    [Fact]
    public async Task AReadThatWasStoppedIsNotOfferedAgain()
    {
        _session.FilteredReadEnds = new QueryOutcome.Cancelled();

        await _tab.ApplyFilterAsync(ByName);

        Assert.Null(_view.ReadAgain);
    }

    [Fact]
    public async Task ARestoredFilterIsReadWithAndStaysWhenTheFirstReadRefusesIt()
    {
        var restore = new SessionTab
        {
            Kind = TabKind.Table,
            Title = "Artist",
            Table = "Artist",
            Filter = SavedFilter.From(ByName),
        };
        _session.RefusesFilter = true;
        var tab = New(restore);

        await tab.RunAsync();

        Assert.Equal(FilterText.Of(ByName), FilterText.Of(_session.PageFilters[^1]));
        Assert.Equal(FilterText.Of(ByName), FilterText.Of(tab.Filter));
        Assert.Equal("error filter.unknown_column", _results.Shown[^1]);
    }

    [Fact]
    public async Task AFilterAndTheObjectKindComeBackFromTheSessionFile()
    {
        var filter = new TableFilter(
            FilterCombinator.Or,
            [
                new FilterRule("ArtistId", FilterOperator.Between, new FilterValue.Pair("1", "9")),
                new FilterRule("Name", FilterOperator.In, new FilterValue.List(["AC/DC", "Accept"])),
                new FilterRule("Name", FilterOperator.IsNotNull, null),
            ],
            "length(Name) > 3");
        var saving = New(kind: ObjectKind.View);
        await saving.ApplyFilterAsync(filter);
        var directory = Directory.CreateTempSubdirectory("tablepro-filter-").FullName;
        try
        {
            var store = new SessionStore(Path.Combine(directory, "session.json"));
            var connection = new SessionConnection
            {
                FilePath = @"C:\chinook.db",
                Name = "chinook",
                Tabs = [saving.Snapshot()],
            };
            store.Save(new SessionState { Connections = [connection] });
            var saved = Assert.Single(Assert.Single(store.Load().Connections).Tabs);

            var restored = New(saved, saved.ObjectKindOr(ObjectKind.Table));
            await restored.RunAsync();
            await restored.LoadStructureAsync(refresh: false);

            Assert.Equal(ObjectKind.View, restored.ObjectKind);
            Assert.Equal(FilterText.Of(filter), FilterText.Of(restored.Filter));
            Assert.Same(restored.Filter, _session.PageFilters[^1]);
            Assert.Equal(ObjectKind.View, _session.StructureReads[^1]);
        }
        finally
        {
            Directory.Delete(directory, recursive: true);
        }
    }

    [Fact]
    public void ATabSavedWithNoKindOrAKindThisBuildDoesNotNameOpensAsTheFallback()
    {
        static ObjectKind Read(string? name) => new SessionTab { ObjectKind = name }.ObjectKindOr(ObjectKind.Table);

        Assert.Equal(ObjectKind.Table, Read(null));
        Assert.Equal(ObjectKind.Table, Read("Hypertable"));
        Assert.Equal(ObjectKind.Table, Read("2"));
        Assert.Equal(ObjectKind.MaterializedView, Read("MaterializedView"));
    }

    [Fact]
    public void ARuleThisBuildCannotReadBackIsLeftOutOfARestoredFilter()
    {
        var saved = new SavedFilter
        {
            Combinator = "Xor",
            Rules =
            [
                new SavedFilterRule { Column = "Name", Operator = "Regex", Values = ["^A"] },
                new SavedFilterRule { Column = "Name", Operator = "1", Values = ["x"] },
                new SavedFilterRule { Column = "ArtistId", Operator = "Between", Values = ["1"] },
                new SavedFilterRule { Column = "", Operator = "Equal", Values = ["7"] },
                new SavedFilterRule { Column = "ArtistId", Operator = "Equal", Values = ["7"] },
            ],
        };

        Assert.Equal("And: ArtistId Equal 7 | ", FilterText.Of(saved.ToFilter()));
        Assert.Null((saved with { Rules = [saved.Rules[0]] }).ToFilter());
    }

    [Fact]
    public async Task TheStructureIsReadOnceAndAgainAfterARefresh()
    {
        await _tab.RunAsync();

        var first = await _tab.LoadStructureAsync(refresh: false);
        var kept = await _tab.LoadStructureAsync(refresh: false);

        Assert.NotNull(first);
        Assert.Same(first, kept);
        Assert.Same(first, _tab.Structure);
        Assert.Equal<ObjectKind>([ObjectKind.Table], _session.StructureReads);

        await _tab.RefreshAsync();
        var afterRefresh = await _tab.LoadStructureAsync(refresh: false);
        var asked = await _tab.LoadStructureAsync(refresh: true);

        Assert.NotSame(first, afterRefresh);
        Assert.NotSame(afterRefresh, asked);
        Assert.Same(asked, _tab.Structure);
        Assert.Equal(3, _session.StructureReads.Count);
    }

    [Fact]
    public async Task AStructureThatCannotBeReadSaysWhyAndIsReadAgainWhenAskedNext()
    {
        _session.StructureFailure = Errors.Of("ffi.not_connected");

        Assert.Null(await _tab.LoadStructureAsync(refresh: false));
        Assert.Equal("ffi.not_connected", Assert.Single(_view.StructureFailures).Code);
        Assert.Null(_tab.Structure);

        _session.StructureFailure = null;

        Assert.NotNull(await _tab.LoadStructureAsync(refresh: false));
        Assert.Equal(2, _session.StructureReads.Count);
    }

    [Fact]
    public async Task AStructureReadNeitherWaitsForThePageNorStopsItAndIsReadOnceForEveryAsk()
    {
        var reading = new Gate();
        _session.ReadingStructure = reading;
        var structure = _tab.LoadStructureAsync(refresh: false);
        var again = _tab.LoadStructureAsync(refresh: false);
        await reading.Reached;

        await _tab.RunAsync();

        Assert.Equal(1_000, _tab.Page.Rows);
        Assert.Equal(0, Assert.Single(_session.Pages).Cancels);
        Assert.False(structure.IsCompleted);

        reading.Open();

        Assert.NotNull(await structure);
        Assert.Same(await structure, await again);
        Assert.Single(_session.StructureReads);
    }

    [Fact]
    public async Task ClosingDuringAStructureReadStopsItAndLetsTheSessionGoOnce()
    {
        var reading = new Gate();
        _session.ReadingStructure = reading;
        var structure = _tab.LoadStructureAsync(refresh: false);
        await reading.Reached;

        await _tab.CloseAsync();

        Assert.Null(await structure);
        Assert.Null(_tab.Structure);
        Assert.Empty(_view.StructureFailures);
        Assert.Equal(1, _session.Releases);
    }

    [Fact]
    public async Task ACloseWaitsForAStructureReadThatDoesNotStopAndKeepsNothingOfIt()
    {
        var reading = new Gate(honorsCancel: false);
        _session.ReadingStructure = reading;
        var structure = _tab.LoadStructureAsync(refresh: false);
        await reading.Reached;

        var closing = _tab.CloseAsync();
        var waited = !closing.IsCompleted;
        reading.Open();
        await closing;

        Assert.True(waited);
        Assert.Null(await structure);
        Assert.Null(_tab.Structure);
        Assert.Equal(1, _session.Releases);
    }

    [Fact]
    public async Task FilterChoicesAreReadOnceAndAgainAfterARefresh()
    {
        await _tab.RunAsync();

        var choices = await _tab.LoadFilterChoicesAsync();
        await _tab.LoadFilterChoicesAsync();

        Assert.Same(_session.Choices, choices);
        Assert.Same(choices, _tab.FilterChoices);
        Assert.Equal(1, _session.ChoicesReads);

        await _tab.RefreshAsync();
        await _tab.LoadFilterChoicesAsync();

        Assert.Equal(2, _session.ChoicesReads);
    }

    [Fact]
    public async Task FilterChoicesThatCannotBeReadSayWhy()
    {
        _session.ChoicesFailure = Errors.Of("catalog.columns_unavailable");

        Assert.Null(await _tab.LoadFilterChoicesAsync());
        Assert.Equal("catalog.columns_unavailable", Assert.Single(_view.ChoicesFailures).Code);
    }

    [Fact]
    public async Task ATableOpenedAgainReadsWithTheFilterItLastHadAndClearForgetsIt()
    {
        var memory = new MemoryFilters();
        var first = New(filters: memory);
        await first.ApplyFilterAsync(ByName);

        var again = New(filters: memory);
        await again.RunAsync();

        Assert.Same(ByName, again.Filter);
        Assert.Same(ByName, _session.PageFilters[^1]);

        await again.ApplyFilterAsync(null);

        Assert.Null(New(filters: memory).Filter);
    }

    [Fact]
    public async Task AFilterTheCoreRefusesIsNotKeptForTheTable()
    {
        var memory = new MemoryFilters();
        var tab = New(filters: memory);
        await tab.RunAsync();
        _session.RefusesFilter = true;

        await tab.ApplyFilterAsync(ByName);

        Assert.Null(New(filters: memory).Filter);
    }

    [Fact]
    public void ARestoredTabKeepsItsOwnFilterOverTheTablesLast()
    {
        var memory = new MemoryFilters();
        memory.Remember(new TableName(null, "Artist"), ByName);

        var restored = New(new SessionTab { Kind = TabKind.Table, Table = "Artist" }, filters: memory);

        Assert.Null(restored.Filter);
    }

    [Fact]
    public async Task ACellsRuleJoinsTheRulesRunningAndOneRunningAlreadyReadsNothing()
    {
        await _tab.RunAsync();
        await _tab.ApplyFilterAsync(ByName);
        var reads = _session.Queries.Count;
        var notAc = new FilterRule("Name", FilterOperator.NotEqual, new FilterValue.One("AC/DC"));

        Assert.True(await _tab.FilterByAsync(notAc));
        Assert.False(await _tab.FilterByAsync(notAc));

        Assert.Equal(FilterCombinator.And, _tab.Filter?.Combinator);
        Assert.Equal<FilterRule>([ByName.Rules[0], notAc], _tab.Filter!.Rules);
        Assert.Equal(reads + 1, _session.Queries.Count);
    }

    [Fact]
    public async Task ACellsRuleTheUserKeptTheirEditsOverIsNotReportedApplied()
    {
        await _tab.RunAsync();
        _tab.CommitEdit(0, 1, "changed");
        _view.ReloadAnswer = SaveBeforeClose.Cancel;

        var applied = await _tab.FilterByAsync(new FilterRule("Name", FilterOperator.Equal, new FilterValue.One("AC/DC")));

        Assert.False(applied);
        Assert.Null(_tab.Filter);
        Assert.True(_tab.HasUnsavedChanges);
    }

    [Fact]
    public async Task AFilterThatFailsAfterItsFirstRowsIsNotRemembered()
    {
        var memory = new MemoryFilters();
        var tab = New(filters: memory);
        await tab.RunAsync();
        _session.StopsAfter = 40;
        _session.StoppedAs = new QueryOutcome.Failed(Errors.Of("operation.sql"));

        await tab.ApplyFilterAsync(ByName);

        Assert.Same(ByName, tab.Filter);
        Assert.Null(New(filters: memory).Filter);
    }

    [Theory]
    [InlineData(false)]
    [InlineData(true)]
    public async Task AClearCutShortAfterItsFirstRowsIsRemembered(bool failed)
    {
        var memory = new MemoryFilters();
        var tab = New(filters: memory);
        await tab.ApplyFilterAsync(ByName);
        _session.StopsAfter = 40;
        _session.StoppedAs = failed ? new QueryOutcome.Failed(Errors.Of("operation.sql")) : new QueryOutcome.Cancelled();

        await tab.ApplyFilterAsync(null);

        Assert.Null(tab.Filter);
        Assert.Null(New(filters: memory).Filter);
    }

    [Fact]
    public async Task ATableOpensWithItsDefaultFilterOverTheOneItLastHad()
    {
        var last = new MemoryFilters();
        last.Remember(new TableName(null, "Artist"), ById);
        var presets = new MemoryPresets { Default = ByName };

        var tab = New(filters: last, presets: presets);
        await tab.RunAsync();

        Assert.Same(ByName, tab.Filter);
        Assert.Same(ByName, _session.PageFilters[^1]);
        Assert.True(tab.ShowsDefaultFilter);

        await tab.ApplyFilterAsync(ById);
        Assert.False(tab.ShowsDefaultFilter);
        Assert.Same(ByName, New(filters: last, presets: presets).Filter);
    }

    // A tab from the last run, and one a foreign key opened, come with the filter they are to show.
    [Fact]
    public void ATabThatComesWithItsOwnFilterKeepsItOverTheDefault()
    {
        var presets = new MemoryPresets { Default = ByName };
        var followed = new SessionTab { Kind = TabKind.Table, Table = "Artist", Filter = SavedFilter.From(ById) };
        var cleared = new SessionTab { Kind = TabKind.Table, Table = "Artist" };

        Assert.True(TableFilters.Same(ById, New(followed, presets: presets).Filter));
        Assert.Null(New(cleared, presets: presets).Filter);
    }

    [Fact]
    public async Task OnlyAFilterThatRanCanBecomeTheDefault()
    {
        var presets = new MemoryPresets();
        var saved = new SessionTab { Kind = TabKind.Table, Table = "Artist", Filter = SavedFilter.From(ByName) };
        _session.RefusesFilter = true;
        var restored = New(saved, presets: presets);
        Assert.False(restored.CanSetDefaultFilter);
        await restored.RunAsync();
        Assert.NotNull(restored.Filter);
        Assert.False(restored.CanSetDefaultFilter);

        _session.RefusesFilter = false;
        await restored.RunAsync();
        Assert.True(restored.CanSetDefaultFilter);

        restored.SetDefaultFilter(restored.Filter);
        Assert.False(restored.CanSetDefaultFilter);
    }

    [Fact]
    public async Task ADefaultFilterOnAColumnThatIsGoneCanBeRemovedSoTheTableOpens()
    {
        var presets = new MemoryPresets { Default = ByName };
        _session.RefusesFilter = true;
        var broken = New(presets: presets);
        await broken.RunAsync();
        Assert.DoesNotContain(_session.PageFilters, filter => filter is null);

        broken.SetDefaultFilter(null);
        await broken.ApplyFilterAsync(null);
        Assert.Null(broken.Filter);

        var again = New(presets: presets);
        await again.RunAsync();
        Assert.Null(again.Filter);
        Assert.Equal(3_503, again.Page.Total);
    }

    private TableTab New(
        SessionTab? restore = null,
        ObjectKind kind = ObjectKind.Table,
        ITableFilters? filters = null,
        ITableFilterPresets? presets = null)
    {
        var tab = new TableTab(
            _session,
            _view,
            _results,
            new TableName(null, "Artist"),
            kind,
            () => new AppSettings(),
            restore,
            filters,
            presets);
        _view.Tab = tab;
        return tab;
    }

    private sealed class MemoryPresets : ITableFilterPresets
    {
        public TableFilter? Default { get; set; }

        public IReadOnlyList<FilterPreset> Presets(TableName table) => [];

        public TableFilter? DefaultFilter(TableName table) => Default;

        public FilterPreset SavePreset(TableName table, FilterPreset preset) => preset;

        public string? RenamePreset(TableName table, Guid id, string name) => null;

        public bool DeletePreset(TableName table, Guid id) => false;

        public void SetDefaultFilter(TableName table, TableFilter? filter) => Default = filter;
    }

    private sealed class MemoryFilters : ITableFilters
    {
        private readonly Dictionary<TableName, TableFilter> _kept = [];

        public TableFilter? Recall(TableName table) => _kept.GetValueOrDefault(table);

        public void Remember(TableName table, TableFilter? filter)
        {
            if (filter is null)
            {
                _kept.Remove(table);
            }
            else
            {
                _kept[table] = filter;
            }
        }
    }
}

internal static class FilterText
{
    public static string Of(TableFilter? filter)
    {
        if (filter is null)
        {
            return "none";
        }

        var rules = filter.Rules.Select(rule => $"{rule.Column} {rule.Operator} {Value(rule.Value)}");
        return $"{filter.Combinator}: {string.Join("; ", rules)} | {filter.RawSql}";
    }

    private static string Value(FilterValue? value) => value switch
    {
        FilterValue.One single => single.Value,
        FilterValue.Pair pair => $"{pair.Low}..{pair.High}",
        FilterValue.List list => $"[{string.Join(", ", list.Values)}]",
        _ => "-",
    };
}
