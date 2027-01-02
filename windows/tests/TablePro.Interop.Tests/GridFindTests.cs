namespace TablePro.Interop.Tests;

// Find and highlight rules over a real SQLite result through the FFI the grid uses (core ADR 0094).
public sealed class GridFindTests
{
    private static readonly PendingOverlay NoEdits = new([], [], [], []);

    private static async Task<(SqliteDatabase Database, QueryRun Run, ResultSet Result)> ReadPeopleAsync()
    {
        var cancellationToken = TestContext.Current.CancellationToken;
        var database = await SqliteDatabase.CreateAsync();
        var run = database.Editor.Run("SELECT id, name, note FROM people ORDER BY id", cancellationToken: cancellationToken);
        Assert.IsType<QueryOutcome.Completed>(await run.Completion);
        var result = run.GetResultSet(0) ?? throw new InvalidOperationException("The run held no set.");
        return (database, run, result);
    }

    private static List<FoundCell> All(GridFind find) =>
        [.. Enumerable.Range(0, (int)find.Count).Select(index => find.Get(index) ?? throw new InvalidOperationException())];

    [Fact]
    public async Task EveryRowIsSearchedIgnoringCaseInTheOrderTheColumnsShow()
    {
        var (database, run, result) = await ReadPeopleAsync();
        await using var _ = database;
        using var __ = run;
        using var ___ = result;

        using var found = await result.FindAsync("LINE", [2, 1], NoEdits, TestContext.Current.CancellationToken);
        using var unicode = await result.FindAsync("zoË", [1, 2], NoEdits, TestContext.Current.CancellationToken);
        using var number = await result.FindAsync("2", [0], NoEdits, TestContext.Current.CancellationToken);

        Assert.Equal([new FoundCell(1, 2)], All(found));
        Assert.False(found.IsCut);
        Assert.Equal([new FoundCell(2, 1)], All(unicode));
        Assert.Equal([new FoundCell(1, 0)], All(number));
        Assert.Equal(0L, found.FirstFrom(2));
        Assert.Equal(0L, found.IndexOf(1, 2));
        Assert.Null(found.IndexOf(1, 1));
        Assert.Equal([new FoundCell(1, 2)], found.InRows(0, 3));
    }

    [Fact]
    public async Task NullIsNeverFoundAndPendingValuesAndNewRowsAreSearched()
    {
        var (database, run, result) = await ReadPeopleAsync();
        await using var _ = database;
        using var __ = run;
        using var ___ = result;
        var overlay = new PendingOverlay(
            [new OverlayCell(0, 1, new PendingCell(PendingKind.Value, "Ada Lovelace"))],
            [0],
            [],
            [[new PendingCell(PendingKind.Default, ""), new PendingCell(PendingKind.Value, "Lovelace"), new PendingCell(PendingKind.Null, "")]]);

        using var nulls = await result.FindAsync("null", [0, 1, 2], NoEdits, TestContext.Current.CancellationToken);
        using var pending = await result.FindAsync("lovelace", [1], overlay, TestContext.Current.CancellationToken);

        Assert.Equal(0L, nulls.Count);
        Assert.Equal([new FoundCell(0, 1), new FoundCell(3, 1)], All(pending));
    }

    [Fact]
    public async Task ACancelledSearchThrowsCancelled()
    {
        var (database, run, result) = await ReadPeopleAsync();
        await using var _ = database;
        using var __ = run;
        using var ___ = result;
        using var cancel = new CancellationTokenSource();
        await cancel.CancelAsync();

        await Assert.ThrowsAnyAsync<OperationCanceledException>(
            () => result.FindAsync("a", [1], NoEdits, cancel.Token));
    }

    [Fact]
    public async Task RulesColourTheRowsAndCellsTheirConditionHoldsFor()
    {
        var (database, run, result) = await ReadPeopleAsync();
        await using var _ = database;
        using var __ = run;
        using var ___ = result;
        var row = HighlightRule.New("name") with { Value = new FilterValue.One("grace"), Color = HighlightColor.Red };
        var cell = HighlightRule.New("note") with
        {
            Operator = FilterOperator.IsNull,
            Value = null,
            Target = HighlightTarget.Cell,
            Color = HighlightColor.Green,
        };

        using var highlighter = result.Highlighter([row, cell]);
        var tints = highlighter.ReadRows(0, 10);

        Assert.False(highlighter.IsEmpty);
        Assert.Equal(2, tints.Count);
        Assert.Equal(0L, tints[0].Row);
        Assert.Null(tints[0].Color);
        Assert.Equal([new CellTint(2, HighlightColor.Green)], tints[0].Cells);
        Assert.Equal(1L, tints[1].Row);
        Assert.Equal(HighlightColor.Red, tints[1].Color);

        highlighter.SetOverlay(new PendingOverlay(
            [new OverlayCell(0, 2, new PendingCell(PendingKind.Value, "noted"))], [0], [], []));
        Assert.Equal([1L], highlighter.ReadRows(0, 10).Select(tint => tint.Row));
    }

    [Fact]
    public void ANewRuleNeedsItsValueAndTheNullTestsNeedNone()
    {
        var rule = HighlightRule.New("status");

        Assert.True(rule.Enabled);
        Assert.Equal(FilterOperator.Equal, rule.Operator);
        Assert.Equal(HighlightColor.Yellow, rule.Color);
        Assert.Equal(HighlightTarget.Row, rule.Target);
        Assert.False(rule.IsValid);
        Assert.True((rule with { Value = new FilterValue.One("x") }).IsValid);
        Assert.True((rule with { Operator = FilterOperator.IsNotNull, Value = null }).IsValid);
        Assert.False((rule with { Operator = FilterOperator.In, Value = new FilterValue.List([]) }).IsValid);
    }

    [Fact]
    public void RulesAreKeptPerScopeSchemaAndTableAndReadBackFromTheFile()
    {
        var folder = Directory.CreateTempSubdirectory("tablepro-highlight-");
        try
        {
            var path = Path.Combine(folder.FullName, "highlight-rules.json");
            var rule = HighlightRule.New("status") with
            {
                Operator = FilterOperator.Between,
                Value = new FilterValue.Pair("1", "9"),
                Color = HighlightColor.Purple,
            };
            using (var file = HighlightRuleFile.Open(path))
            {
                file.SetRules("id:a.main.", "public", "orders", [rule]);
                file.SetRules("id:a.main.", null, "users", [HighlightRule.New("name")]);
                file.SetRules("id:b.main.", "public", "orders", [HighlightRule.New("name")]);
                Assert.False(file.IsProtected);
            }

            using var again = HighlightRuleFile.Open(path);
            var read = Assert.Single(again.Rules("id:a.main.", "public", "orders"));
            Assert.True(read.SameAs(rule));
            Assert.Equal([null, "public"], again.Schemas("id:a.main."));
            again.SetRules("id:a.main.", "public", "orders", []);
            Assert.Empty(again.Rules("id:a.main.", "public", "orders"));
            again.ForgetScopes("id:a.");
            Assert.Empty(again.Rules("id:a.main.", null, "users"));
            Assert.Single(again.Rules("id:b.main.", "public", "orders"));
        }
        finally
        {
            folder.Delete(recursive: true);
        }
    }
}
