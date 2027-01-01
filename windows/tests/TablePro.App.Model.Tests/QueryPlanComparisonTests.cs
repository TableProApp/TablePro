using System.Globalization;
using TablePro.App.Model;
using TablePro.Interop;

namespace TablePro.App.Model.Tests;

public sealed class QueryPlanComparisonTests
{
    [Fact]
    public void RawTextLineDiffMarksUnchangedRemovedAndAddedLines()
    {
        var lines = QueryPlanComparison.DiffLines(
            ["a", "b", "c"],
            ["a", "x", "c", "d"]);

        Assert.Equal(
            [
                new PlanDiffLine(PlanDiffLineKind.Unchanged, "a"),
                new PlanDiffLine(PlanDiffLineKind.Removed, "b"),
                new PlanDiffLine(PlanDiffLineKind.Added, "x"),
                new PlanDiffLine(PlanDiffLineKind.Unchanged, "c"),
                new PlanDiffLine(PlanDiffLineKind.Added, "d"),
            ],
            lines);
    }

    [Fact]
    public void BoundedLinesCapsAtTwoThousandLines()
    {
        var text = string.Join('\n', Enumerable.Range(0, QueryPlanComparison.MaximumComparedLines + 50));

        var (lines, truncated) = QueryPlanComparison.BoundedLines(text);

        Assert.True(truncated);
        Assert.Equal(QueryPlanComparison.MaximumComparedLines, lines.Count);
    }

    [Fact]
    public void CompareUsesStructuredDiffForParsedPlansAndFallsBackToRawText()
    {
        var parsed = QueryPlanComparison.Compare(
            "sqliteQueryPlan",
            "2\t0\t0\tSCAN people",
            "2\t0\t0\tSEARCH people USING INDEX idx_name (name=?)");
        var diff = Assert.IsType<PlanComparisonContent.Diff>(parsed);
        Assert.IsType<PlanVerdict.ShapeChanged>(diff.Value.Verdict);

        var raw = QueryPlanComparison.Compare("plainText", "old\nline", "new\nline");
        var text = Assert.IsType<PlanComparisonContent.RawText>(raw);
        Assert.False(text.Truncated);
        Assert.Contains(text.Lines, l => l.Kind == PlanDiffLineKind.Removed && l.Text == "old");
        Assert.Contains(text.Lines, l => l.Kind == PlanDiffLineKind.Added && l.Text == "new");
    }

    [Fact]
    public void AChangeInALongTextKeepsTheLinesAroundIt()
    {
        string[] before = [.. Enumerable.Range(0, 1_999).Select(line => $"line {line}")];
        string[] after = [.. before[..1_000], "new", .. before[1_000..]];

        var changed = QueryPlanComparison.DiffLines(before, after).Where(line => line.Kind != PlanDiffLineKind.Unchanged);

        Assert.Equal([new PlanDiffLine(PlanDiffLineKind.Added, "new")], changed);
    }

    [Fact]
    public void AnUnchangedPlanOfSeveralStepsReadsAsUnchanged()
    {
        const string plan = "3\t0\t0\tSCAN people\n8\t0\t0\tSEARCH orders USING INDEX by_person (person=?)";

        var diff = Assert.IsType<PlanComparisonContent.Diff>(QueryPlanComparison.Compare("sqliteQueryPlan", plan, plan));

        Assert.IsType<PlanVerdict.Unchanged>(diff.Value.Verdict);
        Assert.Empty(diff.Value.NodeChanges);
    }

    [Fact]
    public void NumbersFollowTheirUnitAndADifferenceShowsOnlyWhereThereIsOne()
    {
        var culture = CultureInfo.InvariantCulture;
        Assert.Equal("52,000,000.25", QueryPlanComparison.Number(52_000_000.25, PlanUnit.Cost, culture));
        Assert.Equal("12.5", QueryPlanComparison.Number(12.5, PlanUnit.Milliseconds, culture));
        Assert.Equal("256", QueryPlanComparison.Number(256.4, PlanUnit.Bytes, culture));
        Assert.Equal("4.0", QueryPlanComparison.Ratio(4, culture));

        var doubled = new PlanFieldChange(
            new PlanField.Summary(PlanSummaryMetric.ExecutionTime),
            PlanUnit.Milliseconds,
            new PlanFieldValue.Number(100),
            new PlanFieldValue.Number(200),
            100,
            2.0,
            HasChange: true);
        Assert.Equal(100, QueryPlanComparison.Delta(doubled));
        Assert.Equal(2.0, QueryPlanComparison.RatioToShow(doubled));
        Assert.Null(QueryPlanComparison.Delta(doubled with { HasChange = false }));
        Assert.Null(QueryPlanComparison.RatioToShow(doubled with { Ratio = 1.001 }));
    }

    [Fact]
    public void APinnedPlanMovesToTheTopAndBack()
    {
        PlanSnapshotSummary Plan(string id, int second) => new(
            id, "SELECT 1", TimeSpan.Zero, DateTimeOffset.FromUnixTimeSeconds(second), IsPinned: false, ByteCount: 1);
        IReadOnlyList<PlanSnapshotSummary> plans = [Plan("new", 3), Plan("middle", 2), Plan("old", 1)];

        var pinned = QueryPlanComparison.WithPin(plans, "old", pinned: true);

        Assert.Equal(["old", "new", "middle"], pinned.Select(plan => plan.Id));
        Assert.True(pinned[0].IsPinned);
        Assert.Equal(plans, QueryPlanComparison.WithPin(pinned, "old", pinned: false));
    }
}
