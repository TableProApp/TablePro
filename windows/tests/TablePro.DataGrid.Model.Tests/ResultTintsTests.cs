using TablePro.Interop;

namespace TablePro.DataGrid.Model.Tests;

// The tints a result grid draws, read from the core in blocks of rows, in the grid's own columns.
[Trait("Needs", "Core")]
public sealed class ResultTintsTests
{
    private const string Orders =
        "SELECT 1 AS id, 'open' AS status, 5 AS amount " +
        "UNION ALL SELECT 2, 'error', 250 " +
        "UNION ALL SELECT 3, 'open', 10";

    [Fact]
    public async Task RulesAndMatchesTintTheGridsColumnsAsItShowsThem()
    {
        await using var database = await CoreDatabase.CreateAsync();
        using var result = await database.QueryAsync(Orders);
        var edited = new EditedGridData(result.Data, GridEdits.None);
        edited.Arrange([2, 1]);
        using var tints = new ResultTints(edited);
        var row = HighlightRule.New("status") with { Value = new FilterValue.One("error"), Color = HighlightColor.Red };
        var cell = HighlightRule.New("amount") with
        {
            Operator = FilterOperator.Greater,
            Value = new FilterValue.One("9"),
            Target = HighlightTarget.Cell,
            Color = HighlightColor.Green,
        };

        tints.SetHighlighter(result.Set.Highlighter([row, cell]));
        var find = await result.Set.FindAsync("open", tints.ShownColumns(), tints.Overlay(), TestContext.Current.CancellationToken);
        tints.SetFind(find, new FoundCell(2, 1));

        Assert.Equal([2, 1], tints.ShownColumns());
        Assert.Equal(new GridTint(null, FindMark.Match), tints.TintOf(0, 1));
        Assert.Equal(default, tints.TintOf(0, 0));
        Assert.Equal(new GridTint(HighlightColor.Green, FindMark.None), tints.TintOf(1, 0));
        Assert.Equal(new GridTint(HighlightColor.Red, FindMark.None), tints.TintOf(1, 1));
        Assert.Equal(new GridTint(HighlightColor.Green, FindMark.None), tints.TintOf(2, 0));
        Assert.Equal(new GridTint(null, FindMark.Current), tints.TintOf(2, 1));
        Assert.Equal(default, tints.TintOf(9, 0));
    }

    [Fact]
    public async Task AnEditTheGridDrawsIsWhatTheRulesReadOnceRefreshed()
    {
        await using var database = await CoreDatabase.CreateAsync();
        using var result = await database.QueryAsync(Orders);
        var edited = new EditedGridData(result.Data, GridEdits.None);
        using var tints = new ResultTints(edited);
        tints.SetHighlighter(result.Set.Highlighter([
            HighlightRule.New("status") with { Value = new FilterValue.One("error"), Color = HighlightColor.Blue },
        ]));
        Assert.Equal(HighlightColor.Blue, tints.TintOf(1, 0).Highlight);

        edited.Edits = new GridEdits(
            new Dictionary<(int Row, int Column), PendingCell> { [(1, 1)] = new(PendingKind.Value, "fixed") },
            new HashSet<int>(),
            [[new PendingCell(PendingKind.Value, "4"), new PendingCell(PendingKind.Value, "error")]]);
        tints.Refresh();

        Assert.Null(tints.TintOf(1, 0).Highlight);
        Assert.Equal(HighlightColor.Blue, tints.TintOf(3, 2).Highlight);
        var overlay = tints.Overlay();
        Assert.Equal(new OverlayCell(1, 1, new Interop.PendingCell(Interop.PendingKind.Value, "fixed")), Assert.Single(overlay.Cells));
        Assert.Single(overlay.Drafts);
    }

    [Fact]
    public async Task NoRuleAndNoFindTintNothing()
    {
        await using var database = await CoreDatabase.CreateAsync();
        using var result = await database.QueryAsync(Orders);
        using var tints = new ResultTints(result.Data);

        tints.SetHighlighter(result.Set.Highlighter([HighlightRule.New("missing") with { Value = new FilterValue.One("x") }]));

        Assert.Equal([0, 1, 2], tints.ShownColumns());
        Assert.True(tints.TintOf(1, 1).IsNone);
        Assert.Empty(tints.Overlay().Cells);
    }
}
