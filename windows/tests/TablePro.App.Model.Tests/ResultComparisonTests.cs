namespace TablePro.App.Model.Tests;

public sealed class ResultComparisonTests
{
    private sealed record FakeSource(
        IReadOnlyList<string> Columns,
        IReadOnlyList<ResultCellToken[]> Rows,
        bool Truncated = false) : IResultComparisonSource
    {
        public int RowCount => Rows.Count;

        public ResultCellToken ReadCell(int row, int column) => Rows[row][column];
    }

    private static ResultCellToken T(string text) => new(ResultCellKind.Text, text);

    private static ResultCellToken N(string value) => new(ResultCellKind.Number, value);

    [Fact]
    public void PairColumnsMatchesExactBeforeCaseInsensitiveAndPairsDuplicatesInOrder()
    {
        var pairs = ResultComparisonEngine.PairColumns(
            ["id", "Name", "name", "left_only"],
            ["name", "NAME", "id", "right_only"]);

        Assert.Equal(5, pairs.Count);
        Assert.Equal(new ResultColumnPair(0, 2, "id"), pairs[0]);
        Assert.Equal(new ResultColumnPair(2, 0, "name"), pairs[1]);
        Assert.Equal(new ResultColumnPair(1, 1, "Name"), pairs[2]);
        Assert.Equal(new ResultColumnPair(3, null, "left_only"), pairs[3]);
        Assert.Equal(new ResultColumnPair(null, 3, "right_only"), pairs[4]);
    }

    [Fact]
    public void KeyComparisonReportsSameChangedOnlyLeftAndOnlyRight()
    {
        var left = new FakeSource(
            ["id", "name"],
            [
                [N("1"), T("Ada")],
                [N("2"), T("Grace")],
                [N("3"), T("Removed")],
            ]);
        var right = new FakeSource(
            ["id", "name"],
            [
                [N("1"), T("Ada")],
                [N("2"), T("Admiral Grace")],
                [N("4"), T("Added")],
            ],
            Truncated: true);

        var result = ResultComparisonEngine.Compare(left, right, [0], TestContext.Current.CancellationToken);

        Assert.True(result.Truncated);
        Assert.Equal(new ResultComparisonSummary(Same: 1, Changed: 1, OnlyLeft: 1, OnlyRight: 1), result.Summary);
        Assert.Equal(ResultRowDiffKind.Changed, result.Rows[1].Kind);
        Assert.Equal([1], result.Rows[1].ChangedPairs);
        Assert.Equal(ResultRowDiffKind.OnlyLeft, result.Rows[2].Kind);
        Assert.Equal(ResultRowDiffKind.OnlyRight, result.Rows[3].Kind);
    }

    [Fact]
    public void KeyComparisonRejectsDuplicateKeys()
    {
        var left = new FakeSource(["id"], [[N("1")], [N("1")]]);
        var right = new FakeSource(["id"], [[N("1")]]);

        Assert.Throws<DuplicateComparisonKeyException>(() => ResultComparisonEngine.Compare(left, right, [0], TestContext.Current.CancellationToken));
    }

    [Fact]
    public void MultisetComparisonDistinguishesNullEmptyTextAndDuplicateRows()
    {
        var left = new FakeSource(
            ["v"],
            [
                [ResultCellToken.Null],
                [T("")],
                [T("x")],
                [T("x")],
            ]);
        var right = new FakeSource(
            ["v"],
            [
                [T("")],
                [T("x")],
                [N("0")],
            ]);

        var result = ResultComparisonEngine.Compare(left, right, [], TestContext.Current.CancellationToken);

        Assert.Equal(new ResultComparisonSummary(Same: 2, Changed: 0, OnlyLeft: 2, OnlyRight: 1), result.Summary);
    }

    [Fact]
    public void MultisetComparisonWithNoMatchedColumnsReportsAllRowsDisjoint()
    {
        var left = new FakeSource(["a"], [[T("1")], [T("2")]]);
        var right = new FakeSource(["b"], [[T("1")]]);

        var result = ResultComparisonEngine.Compare(left, right, [], TestContext.Current.CancellationToken);

        Assert.Equal(new ResultComparisonSummary(Same: 0, Changed: 0, OnlyLeft: 2, OnlyRight: 1), result.Summary);
    }
}
